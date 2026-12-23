// Starter app: shows a title and counts taps. Copied by `./dev new <app>`.
#include "box.h"

static int taps;

static void on_tap(lv_event_t *event)
{
    lv_obj_t *label = lv_event_get_user_data(event);
    lv_label_set_text_fmt(label, "Taps: %d", ++taps);
    box_sound_play(BOX_SOUND_TICK);
}

static void on_settings(lv_event_t *event)
{
    box_settings_add(ui_page_push("Settings"));
}

static lv_obj_t *create_screen(void)
{
    lv_obj_t *screen = ui_screen();
    lv_obj_t *title = ui_text(screen, &ui_font_title, UI_TEXT, "Hello");
    lv_obj_align(title, LV_ALIGN_CENTER, 0, -90);
    lv_obj_t *counter = ui_text(screen, &ui_font_body, UI_TEXT_2, "Taps: 0");
    lv_obj_align(counter, LV_ALIGN_CENTER, 0, -36);
    lv_obj_align(ui_button(screen, "Tap me", UI_BLUE, UI_TEXT, on_tap, counter), LV_ALIGN_CENTER, 0, 50);
    lv_obj_align(ui_icon_button(screen, UI_ICON_SETTINGS, 64, on_settings, NULL), LV_ALIGN_TOP_LEFT, UI_CORNER, UI_CORNER);
    return screen;
}

void app_main(void)
{
    ui_nav_root(create_screen());
}
