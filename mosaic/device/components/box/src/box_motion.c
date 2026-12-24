// The motion sensor (QMI8658), and the picture that turns with the device. What its numbers mean is in motion.c.
#include "box_private.h"

#include <math.h>
#include <stdio.h>
#include "bsp/esp-bsp.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
#include "freertos/task.h"
#include "motion.h"
#include "src/indev/lv_indev_private.h"

#define REG_WHO_AM_I 0x00 // always 5
#define REG_CONTROL  0x02 // interface, accelerometer, gyroscope
#define REG_ENABLE   0x08
#define REG_VALUES   0x35 // x, y, z of acceleration, then of rotation, 16 bits each

#define G           (1 / 8192.0f) // at a range of 4 g
#define DPS         (1 / 64.0f)   // at a range of 512 degrees per second
#define INTERVAL_MS 20
#define TURN_MS     50

static const char *TAG = "motion";
static i2c_master_dev_handle_t sensor;
static bool there;
static portMUX_TYPE lock = portMUX_INITIALIZER_UNLOCKED;
static box_motion_t latest; // as the device is held, not as the picture is turned
static motion_t motion;     // only for the task, except quarter and turned
static int quarter;         // how the picture is turned. With the LVGL lock
static bool locked, auto_turn;
static lv_indev_read_cb_t read_touch;
static float simulated_tilt; // in g

// ---- The sensor ----

static bool start_sensor(void)
{
    uint8_t id = 0, enable = 0x03;
    const uint8_t control[] = {
        0x40, // little-endian, and reading moves on to the next register
        0x16, // 4 g, 112 times a second
        0x56, // 512 degrees per second, as often
    };
    sensor = box_i2c_open(0x6B);
    return box_i2c_read(sensor, REG_WHO_AM_I, &id, 1) && id == 5
           && box_i2c_write(sensor, REG_CONTROL, control, sizeof(control)) && box_i2c_write(sensor, REG_ENABLE, &enable, 1);
}

static bool measure(box_motion_t *m)
{
    int16_t raw[6];
    if (!box_i2c_read(sensor, REG_VALUES, (uint8_t *)raw, sizeof(raw))) {
        return false;
    }
    *m = (box_motion_t){raw[0] * G, raw[1] * G, raw[2] * G, raw[3] * DPS, raw[4] * DPS, raw[5] * DPS};
    return true;
}

static void tell(unsigned happened)
{
    static const struct {
        unsigned what;
        box_event_t event;
    } events[] = {
        {MOTION_TURNED, BOX_EVENT_TURNED},
        {MOTION_SHAKEN, BOX_EVENT_SHAKEN},
        {MOTION_FACE_DOWN, BOX_EVENT_FACE_DOWN},
        {MOTION_FACE_UP, BOX_EVENT_FACE_UP},
    };
    for (int i = 0; i < sizeof(events) / sizeof(events[0]); i++) {
        if (happened & events[i].what) {
            box_event_post(events[i].event);
        }
    }
}

static void motion_task(void *unused)
{
    int64_t before = esp_timer_get_time();
    motion_zero_t zero = {0};
    for (;;) {
        vTaskDelay(pdMS_TO_TICKS(INTERVAL_MS));
        box_motion_t now;
        if (!measure(&now)) {
            continue;
        }
        int64_t time = esp_timer_get_time();
        float dt = (time - before) / 1e6f, speed[] = {now.gx, now.gy, now.gz};
        before = time;
        motion_correct(&zero, speed, dt);
        now.gx = speed[0], now.gy = speed[1], now.gz = speed[2];
        taskENTER_CRITICAL(&lock);
        latest = now;
        taskEXIT_CRITICAL(&lock);
        unsigned happened = motion_update(&motion, &(motion_sample_t){now.x, now.y, now.z, now.gz}, dt);
        tell(happened);
    }
}

// ---- The picture ----

// The panel itself turns what it gets, so this costs nothing while drawing
static void turn_picture(int next)
{
    static const bsp_display_rotation_t rotations[] = {
        BSP_DISPLAY_ROTATE_270, BSP_DISPLAY_ROTATE_0, BSP_DISPLAY_ROTATE_90, BSP_DISPLAY_ROTATE_180,
    };
    int brightness = bsp_display_brightness_get();
    quarter = next;
    bsp_display_brightness_set(0); // or the old picture would show in the new direction
    bsp_display_rotation_set(rotations[quarter]);
    lv_obj_invalidate(lv_screen_active());
    lv_obj_invalidate(lv_layer_top());
    lv_obj_invalidate(lv_layer_sys());
    lv_refr_now(NULL);
    bsp_display_brightness_set(brightness);
}

static bool is_touched(void)
{
    for (lv_indev_t *indev = lv_indev_get_next(NULL); indev; indev = lv_indev_get_next(indev)) {
        if (lv_indev_get_state(indev) == LV_INDEV_STATE_PRESSED) {
            return true;
        }
    }
    return false;
}

static void on_turn(lv_timer_t *timer)
{
    int wanted = auto_turn ? motion.quarter : 0;
    if (!locked && wanted != quarter && !is_touched()) {
        turn_picture(wanted);
    }
}

// Where the finger is on the picture
static void read_turned_touch(lv_indev_t *indev, lv_indev_data_t *data)
{
    read_touch(indev, data);
    int x = data->point.x, y = data->point.y;
    switch (quarter) {
    case 1: data->point = (lv_point_t){y, 479 - x}; break;
    case 2: data->point = (lv_point_t){479 - x, 479 - y}; break;
    case 3: data->point = (lv_point_t){479 - y, x}; break;
    }
}

// ---- For apps ----

// From the axes of the device to those of the picture
static void turn_axes(float *x, float *y)
{
    float right = *x, up = *y;
    switch (quarter) {
    case 1: *x = -up, *y = right; break;
    case 2: *x = -right, *y = -up; break;
    case 3: *x = up, *y = -right; break;
    }
}

box_motion_t box_motion_read(void)
{
    taskENTER_CRITICAL(&lock);
    box_motion_t now = latest;
    taskEXIT_CRITICAL(&lock);
    turn_axes(&now.x, &now.y);
    now.x += simulated_tilt;
    turn_axes(&now.gx, &now.gy);
    return now;
}

int box_motion_turned(void) { return motion.turned; }
int box_motion_quarter(void) { return motion.quarter; }
bool box_motion_is_face_down(void) { return motion.face_down; }
void box_screen_lock_turn(bool lock) { locked = lock; }
bool box_screen_auto_turn(void) { return auto_turn; }

void box_screen_set_auto_turn(bool on)
{
    auto_turn = on;
    box_shared_set_int("auto_turn", on);
}

bool box_motion_is_there(void) { return there; }

void box_motion_simulate(int turns)
{
    motion.quarter = (motion.quarter + turns + 4) % 4;
    motion.turned = turns;
    box_event_emit(BOX_EVENT_TURNED);
}

void box_motion_simulate_tilt(int degrees) { simulated_tilt = -sinf(degrees / 57.3f); }

void box_motion_print(void)
{
    printf("acceleration %.2f %.2f %.2f g, rotation %.1f %.1f %.1f degrees/s, turned %d, picture %d%s\n", latest.x,
           latest.y, latest.z, latest.gx, latest.gy, latest.gz, motion.quarter, quarter, motion.face_down ? ", face down" : "");
}

void box_motion_init(void)
{
    auto_turn = box_shared_get_int("auto_turn", true);
    there = start_sensor();
    if (!there) {
        ESP_LOGE(TAG, "no answer from the sensor");
        return;
    }
    lv_indev_t *touch = bsp_display_get_input_dev();
    read_touch = touch->read_cb;
    lv_indev_set_read_cb(touch, read_turned_touch);
    lv_timer_create(on_turn, TURN_MS, NULL);
    xTaskCreateWithCaps(motion_task, "motion", 4096, NULL, 4, NULL, MALLOC_CAP_SPIRAM); // internal RAM is scarce
}
