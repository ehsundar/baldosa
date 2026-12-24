// The three buttons on the case. + and - are read directly; the one between them belongs to the power
// management chip, which only tells afterwards that it was pressed.
#include "box_private.h"

#include "driver/gpio.h"

#define POLL_MS       20
#define HOLD_MS       600
#define REPEAT_MS     200
#define SIMULATED_MS  80
#define POWER_POLL_MS 100 // it is on the bus that the touch screen needs

typedef struct {
    gpio_num_t gpio; // low while pressed
    int held_ms;
    bool woke; // this press switched the screen on, and does nothing else
} button_t;

static button_t buttons[] = {
    [BOX_KEY_PLUS] = {.gpio = GPIO_NUM_18},
    [BOX_KEY_MINUS] = {.gpio = GPIO_NUM_0}, // "BOOT" on the board: held during a restart, it stops the start
};
#define BUTTONS (sizeof(buttons) / sizeof(buttons[0]))

static box_key_cb_t on_click, on_long_press; // of the module in front, for +
static box_press_cb_t on_press;

// Returns false if the press only switched the screen on, like the touch that does
static bool wake(void)
{
    bool was_off = box_screen_is_off();
    box_screen_wake();
    return !was_off;
}

static void press(box_key_t key, box_press_t how)
{
    if (key == BOX_KEY_PLUS && (on_click || on_long_press)) {
        box_key_cb_t callback = how == BOX_PRESS_CLICK ? on_click : how == BOX_PRESS_HOLD ? on_long_press : NULL;
        if (callback) {
            callback();
        }
    } else if (on_press) {
        on_press(key, how);
    }
}

// Polling in the LVGL task also debounces, and lets the callbacks use LVGL without locking.
static void on_poll(lv_timer_t *timer)
{
    for (int key = 0; key < BUTTONS; key++) {
        button_t *button = &buttons[key];
        if (gpio_get_level(button->gpio) == 0) {
            button->held_ms += POLL_MS;
            if (button->held_ms == 2 * POLL_MS) {
                button->woke = !wake();
            } else if (!button->woke && button->held_ms == HOLD_MS) {
                press(key, BOX_PRESS_HOLD);
            } else if (!button->woke && button->held_ms > HOLD_MS && (button->held_ms - HOLD_MS) % REPEAT_MS == 0) {
                box_screen_wake();
                press(key, BOX_PRESS_REPEAT);
            }
        } else {
            if (!button->woke && button->held_ms >= 2 * POLL_MS && button->held_ms < HOLD_MS) {
                press(key, BOX_PRESS_CLICK);
            }
            button->held_ms = 0;
            button->woke = false;
        }
    }
}

static void on_power_poll(lv_timer_t *timer)
{
    if (box_power_key_pressed() && wake()) {
        press(BOX_KEY_POWER, BOX_PRESS_CLICK);
    }
}

void box_key_init(void)
{
    for (int key = 0; key < BUTTONS; key++) {
        const gpio_config_t config = {
            .pin_bit_mask = 1ULL << buttons[key].gpio,
            .mode = GPIO_MODE_INPUT,
            .pull_up_en = GPIO_PULLUP_ENABLE,
        };
        ESP_ERROR_CHECK(gpio_config(&config));
    }
    lv_timer_create(on_poll, POLL_MS, NULL);
    lv_timer_create(on_power_poll, POWER_POLL_MS, NULL);
}

// For ./dev send, so that a game sees it too
static uint32_t simulated_at[BUTTONS];

bool box_key_is_down(box_key_t key)
{
    return key < BUTTONS && (gpio_get_level(buttons[key].gpio) == 0
                             || (simulated_at[key] && lv_tick_elaps(simulated_at[key]) < SIMULATED_MS));
}

void box_key_set(box_key_cb_t click, box_key_cb_t long_press)
{
    on_click = click;
    on_long_press = long_press;
}

void box_keys_set(box_press_cb_t callback)
{
    on_press = callback;
}

void box_key_simulate(box_key_t key, box_press_t how)
{
    if (key < BUTTONS) {
        simulated_at[key] = LV_MAX(lv_tick_get(), 1);
    }
    if (wake()) {
        press(key, how);
    }
}
