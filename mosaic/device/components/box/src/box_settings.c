#include "box_private.h"

#include <stdio.h>

static lv_obj_t *time_row, *date_row; // NULL unless the settings page exists

static void show_clock(void)
{
    if (time_row == NULL) {
        return; // the wheels were opened from somewhere else
    }
    struct tm now = box_clock_now();
    char text[24] = "Not set";
    if (box_clock_is_set()) {
        strftime(text, sizeof(text), "%H:%M", &now);
    }
    ui_row_set_value(time_row, text);
    if (box_clock_is_set()) {
        strftime(text, sizeof(text), "%e %b %Y", &now);
    }
    ui_row_set_value(date_row, text);
}

static void on_clock_timer(lv_timer_t *timer) { show_clock(); }
static void on_page_deleted(lv_event_t *event)
{
    lv_timer_delete(lv_event_get_user_data(event));
    time_row = date_row = NULL;
}

// ---- Time and date wheels ----

static void set_clock_field(int value, void *field)
{
    struct tm now = box_clock_is_set() ? box_clock_now() : (struct tm){.tm_year = 126, .tm_mday = 1};
    switch ((char)(intptr_t)field) {
    case 'H': now.tm_hour = value; now.tm_sec = 0; break;
    case 'M': now.tm_min = value; now.tm_sec = 0; break;
    case 'd': now.tm_mday = value; break;
    case 'm': now.tm_mon = value - 1; break;
    case 'Y': now.tm_year = value - 1900; break;
    }
    box_clock_set(now);
    show_clock();
}

static lv_obj_t *wheel_row(const char *title)
{
    lv_obj_t *content = ui_page_push(title);
    lv_obj_set_scrollable(content, false);
    lv_obj_t *row = ui_box(content);
    lv_obj_set_width(row, lv_pct(100));
    lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(row, UI_GAP_S, 0);
    return row;
}

static void add_wheel(lv_obj_t *row, int min, int max, int value, const char *format, char field)
{
    lv_obj_t *wheel = ui_wheel(row, min, max, 1, value, format, set_clock_field, (void *)(intptr_t)field);
    lv_obj_set_flex_grow(wheel, 1);
}

void box_clock_edit_time(void)
{
    struct tm now = box_clock_now();
    lv_obj_t *row = wheel_row("Time");
    add_wheel(row, 0, 23, now.tm_hour, "%02d", 'H');
    add_wheel(row, 0, 59, now.tm_min, "%02d", 'M');
}

void box_clock_edit_date(void)
{
    struct tm now = box_clock_now();
    lv_obj_t *row = wheel_row("Day, month, year");
    add_wheel(row, 1, 31, now.tm_mday, "%d", 'd');
    add_wheel(row, 1, 12, now.tm_mon + 1, "%02d", 'm');
    add_wheel(row, 2026, 2060, now.tm_year + 1900, "%d", 'Y');
}

static void on_time(lv_event_t *event) { box_clock_edit_time(); }
static void on_date(lv_event_t *event) { box_clock_edit_date(); }

// ---- Sound and screen ----

static void on_volume(int value, void *unused)
{
    box_sound_set_volume(value);
    box_sound_play(BOX_SOUND_UP);
}

static void on_brightness_drag(int value, void *unused) { box_screen_set_brightness(value, false); }
static void on_brightness_done(int value, void *unused) { box_screen_set_brightness(value, true); }
static void on_always_on(int value, void *unused) { box_screen_set_always_on(value); }

void box_settings_add(lv_obj_t *page)
{
    lv_obj_t *sound = ui_group(page, "Volume and brightness");
    ui_row_slider(sound, UI_ICON_SOUND, 0, 100, box_sound_volume(), NULL, on_volume, NULL);
    ui_row_slider(sound, UI_ICON_BRIGHTNESS, 10, 100, box_screen_brightness(), on_brightness_drag,
                  on_brightness_done, NULL);

    lv_obj_t *device = ui_group(page, "Device");
    ui_row_switch(device, "Always on", box_screen_always_on(), on_always_on, NULL);
    time_row = ui_row(device, "Time", "", on_time, NULL);
    date_row = ui_row(device, "Date", "", on_date, NULL);
    box_battery_t battery = box_battery_read();
    if (battery.present) {
        char text[24];
        snprintf(text, sizeof(text), battery.charging ? "%d%%, charging" : "%d%%", battery.percent);
        ui_row(device, "Battery", text, NULL, NULL);
    }

    show_clock();
    lv_obj_add_event_cb(page, on_page_deleted, LV_EVENT_DELETE, lv_timer_create(on_clock_timer, 1000, NULL));
}
