#include "box_private.h"

#include <string.h>
#include "bsp/esp-bsp.h"
#include "esp_heap_caps.h"
#include "esp_log.h"

static const char *TAG = "box";

void box_start(void)
{
    box_store_init();
    // As bsp_display_start(), but with twice the stack: drawing needs more of it the deeper a screen is
    // nested, and 8 KB were not enough for BUI screens. It has to be internal, because callbacks write to flash.
    bsp_display_cfg_t config = {
        .lv_adapter_cfg = ESP_LV_ADAPTER_DEFAULT_CONFIG(),
        .rotation = ESP_LV_ADAPTER_ROTATE_0,
        .tear_avoid_mode = ESP_LV_ADAPTER_TEAR_AVOID_MODE_NONE,
        .touch_flags = {.swap_xy = 1, .mirror_y = 1},
    };
    config.lv_adapter_cfg.task_stack_size = BOX_DRAW_STACK;
    lv_display_t *display = bsp_display_start_with_config(&config);
    if (display == NULL) {
        ESP_LOGE(TAG, "display failed to start");
        abort();
    }

    box_lock();
    ui_init(display);
    box_battery_init();
    box_clock_init();
    box_screen_init();
    box_key_init();
    box_console_init();
    box_home_init(); // this and the next after everything that creates a touch input
    box_touch_init();
    box_motion_init();
    box_event_init();
    box_unlock();

    ESP_LOGI(TAG, "API %d started, free internal RAM %u KB, free PSRAM %u KB", BOX_API,
             (unsigned)(heap_caps_get_free_size(MALLOC_CAP_INTERNAL) / 1024),
             (unsigned)(heap_caps_get_free_size(MALLOC_CAP_SPIRAM) / 1024));
}

void box_lock(void)
{
    // Ignore the result: bsp_display_lock() passes on ESP_OK as a bool, so success looks like false.
    bsp_display_lock(-1);
}

void box_unlock(void)
{
    bsp_display_unlock();
}

static void (*on_close)(void);

void box_close_set(void (*callback)(void))
{
    on_close = callback;
}

void box_app_begin(const char *id)
{
    box_store_select(id);
    box_file_select(id);
    box_console_begin_app();
}

void box_app_end(void)
{
    if (on_close) {
        on_close(); // it may still save something
        on_close = NULL;
    }
    box_key_set(NULL, NULL);
    box_screen_keep_on(false);
    box_screen_lock_turn(false);
    box_event_set(NULL);
    box_microphone_listen(false);
    box_record_drop();
    box_console_forget_app();
    box_store_select(NULL);
    box_file_select(NULL);
}

i2c_master_dev_handle_t box_i2c_open(uint8_t address)
{
    const i2c_device_config_t config = {.device_address = address, .scl_speed_hz = 400000};
    i2c_master_dev_handle_t device = NULL;
    ESP_ERROR_CHECK(i2c_master_bus_add_device(bsp_i2c_get_handle(), &config, &device));
    return device;
}

bool box_i2c_read(i2c_master_dev_handle_t device, uint8_t reg, uint8_t *data, size_t size)
{
    return i2c_master_transmit_receive(device, &reg, 1, data, size, 50) == ESP_OK;
}

bool box_i2c_write(i2c_master_dev_handle_t device, uint8_t reg, const uint8_t *data, size_t size)
{
    uint8_t buffer[16];
    assert(size < sizeof(buffer));
    buffer[0] = reg;
    memcpy(buffer + 1, data, size);
    return i2c_master_transmit(device, buffer, size + 1, 50) == ESP_OK;
}
