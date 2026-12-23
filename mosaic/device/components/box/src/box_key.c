#include "box_private.h"

#include "driver/gpio.h"

#define KEY_GPIO GPIO_NUM_18 // low while pressed
#define POLL_MS  20
#define LONG_MS  600

static box_key_cb_t on_click, on_long_press;

static void fire(box_key_cb_t callback)
{
    box_screen_wake();
    if (callback) {
        callback();
    }
}

// Polling in the LVGL task also debounces, and lets the callbacks use LVGL without locking.
static void on_poll(lv_timer_t *timer)
{
    static int held_ms;
    if (gpio_get_level(KEY_GPIO) == 0) {
        held_ms += POLL_MS;
        if (held_ms == LONG_MS) {
            fire(on_long_press);
        }
    } else {
        if (held_ms >= 2 * POLL_MS && held_ms < LONG_MS) {
            fire(on_click);
        }
        held_ms = 0;
    }
}

void box_key_init(void)
{
    const gpio_config_t config = {.pin_bit_mask = 1ULL << KEY_GPIO, .mode = GPIO_MODE_INPUT};
    ESP_ERROR_CHECK(gpio_config(&config));
    lv_timer_create(on_poll, POLL_MS, NULL);
}

void box_key_set(box_key_cb_t click, box_key_cb_t long_press)
{
    on_click = click;
    on_long_press = long_press;
}

void box_key_simulate(bool long_press)
{
    fire(long_press ? on_long_press : on_click);
}
