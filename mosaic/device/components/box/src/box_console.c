// Commands over USB, used by board/console.py. Every command is one line and is answered with "#OK"
// or "#ERROR ...". They let a developer, or Claude, operate the app and see the screen from the Mac.
#include "box_private.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "bsp/esp-bsp.h"
#include "driver/usb_serial_jtag.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

#define MAX_COMMANDS 16

static struct {
    const char *name;
    box_command_cb_t callback;
} commands[MAX_COMMANDS];
static int command_count, system_count; // the system's commands come first

void box_console_add(const char *name, box_command_cb_t callback)
{
    assert(command_count < MAX_COMMANDS);
    commands[command_count].name = name;
    commands[command_count++].callback = callback;
}

void box_console_begin_app(void)
{
    system_count = command_count;
}

void box_console_forget_app(void)
{
    command_count = system_count;
}

bool box_console_read(void *data, size_t size)
{
    for (size_t done = 0; done < size;) {
        int count = usb_serial_jtag_read_bytes((uint8_t *)data + done, size - done, pdMS_TO_TICKS(3000));
        if (count <= 0) {
            return false;
        }
        done += count;
    }
    return true;
}

// ---- Simulated finger ----

static lv_point_t finger;
static bool finger_down;

static void read_finger(lv_indev_t *indev, lv_indev_data_t *data)
{
    data->point = finger;
    data->state = finger_down ? LV_INDEV_STATE_PRESSED : LV_INDEV_STATE_RELEASED;
}

static void move_finger(int x, int y, bool down)
{
    box_lock();
    finger = (lv_point_t){x, y};
    finger_down = down;
    box_unlock();
}

static void drag(int x1, int y1, int x2, int y2, int duration_ms)
{
    int steps = LV_MAX(duration_ms / 20, 1);
    for (int i = 0; i <= steps; i++) {
        move_finger(x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps, true);
        vTaskDelay(pdMS_TO_TICKS(20));
    }
    vTaskDelay(pdMS_TO_TICKS(40));
    move_finger(x2, y2, false);
    vTaskDelay(pdMS_TO_TICKS(60));
}

// ---- Screenshot: redraw everything and keep a copy of what is sent to the panel ----

static uint16_t *shot;

static void on_flush(lv_event_t *event)
{
    if (shot == NULL) {
        return;
    }
    const lv_area_t *area = lv_event_get_param(event);
    const lv_draw_buf_t *buffer = lv_display_get_buf_active(lv_event_get_target(event));
    for (int y = area->y1; y <= area->y2; y++) {
        memcpy(shot + y * 480 + area->x1, buffer->data + (y - area->y1) * buffer->header.stride,
               lv_area_get_width(area) * sizeof(uint16_t));
    }
}

static int drop_log(const char *format, va_list args)
{
    return 0;
}

static bool send_screenshot(void)
{
    size_t size = 480 * 480 * sizeof(uint16_t);
    uint16_t *pixels = heap_caps_calloc(1, size, MALLOC_CAP_SPIRAM);
    if (pixels == NULL) {
        return false;
    }
    box_lock();
    shot = pixels;
    lv_obj_invalidate(lv_screen_active());
    lv_refr_now(NULL);
    shot = NULL;
    box_unlock();

    vprintf_like_t log = esp_log_set_vprintf(drop_log); // log lines would end up inside the picture
    printf("#SHOT 480 480\n");
    fflush(stdout);
    vTaskDelay(pdMS_TO_TICKS(50));
    size_t sent = 0;
    while (sent < size) {
        int count = usb_serial_jtag_write_bytes((uint8_t *)pixels + sent, LV_MIN(size - sent, 2048),
                                                pdMS_TO_TICKS(1000));
        if (count <= 0) {
            break; // nobody is reading
        }
        sent += count;
    }
    usb_serial_jtag_wait_tx_done(pdMS_TO_TICKS(1000));
    esp_log_set_vprintf(log);
    free(pixels);
    return sent == size;
}

// ---- Command loop ----

// These draw, which takes more stack the deeper a screen is nested
static const char *const stack_tasks[] = {"console", "lvgl", "swdraw"};

// The name and password arrive in hexadecimal, because both may contain spaces and other characters.
static bool from_hex(const char *hex, size_t length, char *text, size_t size)
{
    if (length % 2 || length / 2 >= size) {
        return false;
    }
    for (size_t i = 0; i < length / 2; i++) {
        unsigned value;
        if (sscanf(hex + 2 * i, "%2x", &value) != 1) {
            return false;
        }
        text[i] = value;
    }
    text[length / 2] = '\0';
    return true;
}

static bool add_wifi(const char *args)
{
    char name[BOX_WIFI_NAME_SIZE], password[BOX_WIFI_PASSWORD_SIZE];
    size_t length = strcspn(args, " ");
    const char *rest = args + length + (args[length] == ' ');
    return length > 0 && from_hex(args, length, name, sizeof(name))
           && from_hex(rest, strlen(rest), password, sizeof(password)) && box_wifi_save(name, password);
}

static bool run_command(char *line)
{
    char *args = strchr(line, ' ');
    if (args) {
        *args++ = '\0';
    } else {
        args = line + strlen(line);
    }

    int a, b, c, d, duration = 200;
    if (strcmp(line, "shot") == 0) {
        return send_screenshot();
    } else if (strcmp(line, "tap") == 0 && sscanf(args, "%d %d", &a, &b) == 2) {
        drag(a, b, a, b, 60);
        return true;
    } else if (strcmp(line, "drag") == 0 && sscanf(args, "%d %d %d %d %d", &a, &b, &c, &d, &duration) >= 4) {
        drag(a, b, c, d, duration);
        return true;
    }

    box_lock();
    bool found = true;
    if (strcmp(line, "key") == 0) {
        // "key [plus|minus|power] [long]"
        box_key_simulate(strstr(args, "minus")   ? BOX_KEY_MINUS
                         : strstr(args, "power") ? BOX_KEY_POWER
                                                 : BOX_KEY_PLUS,
                         strstr(args, "long") ? BOX_PRESS_HOLD : BOX_PRESS_CLICK);
    } else if (strcmp(line, "turn") == 0) {
        box_motion_simulate(strstr(args, "clockwise") == args ? -1 : 1);
    } else if (strcmp(line, "tilt") == 0) {
        box_motion_simulate_tilt(atoi(args));
    } else if (strcmp(line, "event") == 0 && args[0]) {
        box_event_emit(atoi(args)); // by its number in box_event_t
    } else if (strcmp(line, "sensors") == 0) {
        box_motion_print();
        box_microphone_print();
    } else if (strcmp(line, "time") == 0 && atoll(args) > 0) {
        time_t local = atoll(args);
        struct tm fields;
        gmtime_r(&local, &fields);
        box_clock_set(fields);
    } else if (strcmp(line, "info") == 0) {
        printf("free internal RAM %u KB (lowest %u, largest piece %u), free PSRAM %u KB, brightness %d%%\n",
               (unsigned)(heap_caps_get_free_size(MALLOC_CAP_INTERNAL) / 1024),
               (unsigned)(heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL) / 1024),
               (unsigned)(heap_caps_get_largest_free_block(MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA) / 1024),
               (unsigned)(heap_caps_get_free_size(MALLOC_CAP_SPIRAM) / 1024), bsp_display_brightness_get());
        for (int i = 0; i < sizeof(stack_tasks) / sizeof(stack_tasks[0]); i++) {
            TaskHandle_t task = xTaskGetHandle(stack_tasks[i]);
            if (task) {
                printf("%s: %u bytes of stack never used\n", stack_tasks[i], (unsigned)uxTaskGetStackHighWaterMark(task));
            }
        }
    } else if (strcmp(line, "wifi") == 0) {
        box_wifi_print();
    } else if (strcmp(line, "wifi_add") == 0) {
        found = add_wifi(args);
    } else if (strcmp(line, "wifi_remove") == 0) {
        found = box_wifi_remove(args);
    } else if (strcmp(line, "forget") == 0) {
        box_store_forget();
        box_file_forget_app();
    } else {
        found = false;
        for (int i = 0; i < command_count && !found; i++) {
            if (strcmp(line, commands[i].name) == 0) {
                commands[i].callback(args);
                found = true;
            }
        }
    }
    box_unlock();
    return found;
}

static void console_task(void *arg)
{
    static char line[256];
    size_t length = 0;
    for (;;) {
        char c;
        if (usb_serial_jtag_read_bytes(&c, 1, portMAX_DELAY) != 1) {
            continue;
        }
        if (c != '\n') {
            if (length < sizeof(line) - 1) {
                line[length++] = c;
            }
            continue;
        }
        line[length] = '\0';
        length = 0;
        if (line[0]) {
            printf(run_command(line) ? "\n#OK\n" : "\n#ERROR unknown or failed command\n");
            fflush(stdout);
        }
    }
}

void box_console_init(void)
{
    usb_serial_jtag_driver_config_t config = {.tx_buffer_size = 4096, .rx_buffer_size = 2048};
    if (usb_serial_jtag_driver_install(&config) != ESP_OK) {
        ESP_LOGE("console", "not available");
        return;
    }
    lv_indev_t *indev = lv_indev_create();
    lv_indev_set_type(indev, LV_INDEV_TYPE_POINTER);
    lv_indev_set_read_cb(indev, read_finger);
    lv_display_add_event_cb(lv_display_get_default(), on_flush, LV_EVENT_FLUSH_START, NULL);
    xTaskCreate(console_task, "console", BOX_DRAW_STACK, NULL, 4, NULL); // screenshots render in this task
}
