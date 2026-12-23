// Starter app: shows a title and counts taps. Copied by `./dev new <app>`.
#include "bsp/esp-bsp.h"
#include "esp_app_desc.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "lvgl.h"

static const char *TAG = "app";

static void on_tap(lv_event_t *event)
{
    static int taps;
    lv_obj_t *label = lv_event_get_user_data(event);

    taps++;
    lv_label_set_text_fmt(label, "Taps: %d", taps);
    ESP_LOGI(TAG, "tap %d", taps);
}

static void create_ui(void)
{
    lv_obj_t *screen = lv_screen_active();
    lv_obj_set_style_bg_color(screen, lv_color_black(), 0);
    lv_obj_set_style_text_color(screen, lv_color_white(), 0);

    lv_obj_t *title = lv_label_create(screen);
    lv_label_set_text(title, esp_app_get_description()->project_name);
    lv_obj_set_style_text_font(title, &lv_font_montserrat_48, 0);
    lv_obj_align(title, LV_ALIGN_CENTER, 0, -30);

    lv_obj_t *counter = lv_label_create(screen);
    lv_label_set_text(counter, "Tap the screen");
    lv_obj_set_style_text_font(counter, &lv_font_montserrat_28, 0);
    lv_obj_align(counter, LV_ALIGN_CENTER, 0, 40);

    lv_obj_add_event_cb(screen, on_tap, LV_EVENT_CLICKED, counter);
}

void app_main(void)
{
    if (bsp_display_start() == NULL) {
        ESP_LOGE(TAG, "display failed to start");
        return;
    }

    // LVGL runs in its own task, so every LVGL call from here needs the lock.
    bsp_display_lock(-1);
    create_ui();
    bsp_display_unlock();

    ESP_LOGI(TAG, "ready, free internal RAM %u KB, free PSRAM %u KB",
             (unsigned)(heap_caps_get_free_size(MALLOC_CAP_INTERNAL) / 1024),
             (unsigned)(heap_caps_get_free_size(MALLOC_CAP_SPIRAM) / 1024));
}
