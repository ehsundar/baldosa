// Home screen: the time, the store, the settings and all installed apps.
#include <stdint.h>
#include "apps.h"
#include "box_system.h"
#include "loader.h"
#include "pages.h"

#define COLUMN ((480 - 2 * UI_EDGE) / 3)
#define HEADER 48 // height of the clock

static lv_obj_t *grid, *clock_label;

static void on_store(lv_event_t *event) { store_page_open(); }
static void on_settings(lv_event_t *event) { settings_page_open(); }

static void on_app(lv_event_t *event)
{
    loader_open(apps_get((intptr_t)lv_event_get_user_data(event))->id);
}

static void add(lv_obj_t *tile, const char *name, lv_event_cb_t on_click, void *user_data)
{
    lv_obj_t *cell = lv_obj_get_parent(tile);
    lv_obj_set_size(cell, COLUMN, LV_SIZE_CONTENT);
    lv_obj_set_flex_flow(cell, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_flex_align(cell, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_row(cell, UI_GAP_S, 0);
    lv_obj_set_style_opa(tile, LV_OPA_60, LV_STATE_PRESSED);
    lv_obj_set_clickable(tile, true);
    lv_obj_set_ext_click_area(tile, UI_GAP);
    lv_obj_add_event_cb(tile, on_click, LV_EVENT_CLICKED, user_data);

    lv_obj_t *label = ui_text(cell, &ui_font_caption, UI_TEXT, name);
    lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_DOTS);
    lv_obj_set_size(label, COLUMN - UI_GAP_S, lv_font_get_line_height(&ui_font_caption));
    lv_obj_set_style_text_align(label, LV_TEXT_ALIGN_CENTER, 0);
}

void home_refresh(void)
{
    const int size = 124;
    lv_obj_clean(grid);
    add(tile_create_symbol(ui_box(grid), size, UI_BLUE, UI_ICON_STORE), "Store", on_store, NULL);
    add(tile_create_symbol(ui_box(grid), size, UI_SURFACE_3, UI_ICON_SETTINGS), "Settings", on_settings, NULL);
    for (int i = 0; i < apps_count(); i++) {
        const manifest_t *app = apps_get(i);
        add(tile_create(ui_box(grid), size, lv_color_hex(app->color), app->icon), app->name, on_app,
            (void *)(intptr_t)i);
    }
}

static void show_clock(lv_timer_t *timer)
{
    static int shown = -1;
    struct tm now = box_clock_now();
    int minute = box_clock_is_set() ? now.tm_hour * 60 + now.tm_min : -2;
    if (minute != shown) {
        shown = minute;
        if (minute >= 0) {
            lv_label_set_text_fmt(clock_label, "%02d:%02d", now.tm_hour, now.tm_min);
        } else {
            lv_label_set_text(clock_label, "mosaic");
        }
    }
}

lv_obj_t *home_create(void)
{
    lv_obj_t *screen = ui_screen();
    clock_label = ui_text(screen, &ui_font_headline, UI_TEXT, "");
    lv_obj_align(clock_label, LV_ALIGN_TOP_MID, 0, UI_EDGE);
    show_clock(NULL);
    lv_timer_create(show_clock, 1000, NULL);

    grid = ui_box(screen);
    lv_obj_set_size(grid, 480, 480 - HEADER);
    lv_obj_align(grid, LV_ALIGN_BOTTOM_MID, 0, 0);
    lv_obj_set_flex_flow(grid, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_style_pad_hor(grid, UI_EDGE, 0);
    lv_obj_set_style_pad_top(grid, UI_GAP_S, 0);
    lv_obj_set_style_pad_bottom(grid, 2 * UI_MARGIN, 0);
    lv_obj_set_style_pad_row(grid, UI_GAP, 0);
    lv_obj_set_clickable(grid, true);
    lv_obj_set_scrollable(grid, true);
    lv_obj_set_scroll_dir(grid, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(grid, LV_SCROLLBAR_MODE_OFF);
    home_refresh();
    return screen;
}
