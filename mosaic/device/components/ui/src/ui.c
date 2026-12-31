#include "ui.h"

void ui_init(lv_display_t *display)
{
    // Only matters for plain LVGL widgets that an app uses next to this kit.
    lv_display_set_theme(display, lv_theme_default_init(display, UI_BLUE, UI_GREEN, true, &ui_font_body));
}

lv_obj_t *ui_screen(void)
{
    lv_obj_t *screen = lv_obj_create(NULL);
    lv_obj_remove_style_all(screen);
    lv_obj_set_style_bg_color(screen, UI_BACKGROUND, 0);
    lv_obj_set_style_bg_opa(screen, LV_OPA_COVER, 0);
    lv_obj_set_style_text_font(screen, &ui_font_body, 0);
    lv_obj_set_style_text_color(screen, UI_TEXT, 0);
    lv_obj_set_scrollable(screen, false);
    return screen;
}

lv_obj_t *ui_box(lv_obj_t *parent)
{
    lv_obj_t *box = lv_obj_create(parent);
    lv_obj_remove_style_all(box);
    lv_obj_set_size(box, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
    lv_obj_set_scrollable(box, false);
    lv_obj_set_clickable(box, false);
    return box;
}

lv_obj_t *ui_text(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *text)
{
    lv_obj_t *label = lv_label_create(parent);
    lv_obj_set_style_text_font(label, font, 0);
    lv_obj_set_style_text_color(label, color, 0);
    lv_obj_set_style_base_dir(label, LV_BASE_DIR_AUTO, 0); // Persian starts at the right
    lv_label_set_text(label, text);
    return label;
}

lv_obj_t *ui_icon(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *icon)
{
    return ui_text(parent, font, color, icon);
}
