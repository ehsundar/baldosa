// Demo of ui_glass(): a floating button over a colourful list. Tap it to compare glass with a solid button,
// or tap a row for a page whose content scrolls under the blurred header.
//   ./dev send bench    prints the time per frame while scrolling
#include <stdio.h>
#include "esp_timer.h"
#include "box.h"

static lv_obj_t *list;
static lv_obj_t *buttons[2]; // solid, glass
static lv_obj_t *page;       // while it is open

static void show(bool glass)
{
    lv_obj_set_hidden(buttons[0], glass);
    lv_obj_set_hidden(buttons[1], !glass);
}

static void on_tap(lv_event_t *event)
{
    show(lv_event_get_target_obj(event) == buttons[0]);
}

static void on_page_delete(lv_event_t *event)
{
    page = NULL;
}

static void measure(const char *name, lv_obj_t *scroller)
{
    enum { FRAMES = 20 };
    lv_obj_scroll_to_y(scroller, 0, LV_ANIM_OFF);
    lv_refr_now(NULL);
    int64_t start = esp_timer_get_time();
    for (int i = 1; i <= FRAMES; i++) {
        lv_obj_scroll_to_y(scroller, i * 7, LV_ANIM_OFF);
        lv_refr_now(NULL);
    }
    printf("%s: %d us per frame\n", name, (int)(esp_timer_get_time() - start) / FRAMES);
}

static void on_bench(const char *args)
{
    if (page) {
        measure("page", page);
        return;
    }
    show(false);
    measure("solid", list);
    show(true);
    measure("glass", list);
}

static void add_rows(lv_obj_t *parent, lv_event_cb_t on_click)
{
    const lv_color_t colors[] = {UI_RED, UI_ORANGE, UI_YELLOW, UI_GREEN, UI_TEAL, UI_BLUE, UI_INDIGO, UI_PINK};
    for (int i = 0; i < 24; i++) {
        lv_obj_t *row = ui_box(parent);
        lv_obj_set_size(row, lv_pct(100), 72);
        lv_obj_set_style_bg_color(row, colors[i % 8], 0);
        lv_obj_set_style_bg_opa(row, LV_OPA_COVER, 0);
        lv_obj_set_style_radius(row, UI_RADIUS, 0);
        lv_obj_t *text = ui_text(row, &ui_font_headline, UI_TEXT, "");
        lv_label_set_text_fmt(text, "Row %d with some text", i + 1);
        lv_obj_center(text);
        if (on_click) {
            lv_obj_set_clickable(row, true);
            lv_obj_add_event_cb(row, on_click, LV_EVENT_CLICKED, NULL);
        }
    }
}

static void on_row(lv_event_t *event)
{
    page = ui_page_push("Header");
    add_rows(page, NULL);
    lv_obj_add_event_cb(page, on_page_delete, LV_EVENT_DELETE, NULL);
}

static lv_obj_t *create_screen(void)
{
    lv_obj_t *screen = ui_screen();
    list = ui_box(screen);
    lv_obj_set_size(list, lv_pct(100), lv_pct(100));
    lv_obj_set_flex_flow(list, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(list, UI_GAP_S, 0);
    lv_obj_set_scrollable(list, true);
    lv_obj_set_clickable(list, true);
    lv_obj_set_scroll_dir(list, LV_DIR_VER);

    add_rows(list, on_row);

    for (int i = 0; i < 2; i++) {
        buttons[i] = ui_button(screen, i ? "Glass" : "Solid", UI_SURFACE_2, UI_TEXT, on_tap, NULL);
        lv_obj_set_width(buttons[i], 240);
        lv_obj_align(buttons[i], LV_ALIGN_BOTTOM_MID, 0, -40);
    }
    ui_glass(buttons[1]);
    show(true);
    return screen;
}

void app_main(void)
{
    ui_nav_root(create_screen());
    box_console_add("bench", on_bench);
}
