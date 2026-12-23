#include <stdio.h>
#include <string.h>
#include "ui.h"

// ---- Buttons ----

static lv_obj_t *button_base(lv_obj_t *parent, lv_event_cb_t on_click, void *user_data)
{
    static const lv_style_prop_t props[] = {
        LV_STYLE_TRANSFORM_WIDTH, LV_STYLE_TRANSFORM_HEIGHT, LV_STYLE_OPA, 0,
    };
    static lv_style_transition_dsc_t transition;
    lv_style_transition_dsc_init(&transition, props, lv_anim_path_ease_out, 120, 0, NULL);

    lv_obj_t *button = lv_obj_create(parent);
    lv_obj_remove_style_all(button);
    lv_obj_set_scrollable(button, false);
    lv_obj_set_style_radius(button, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_opa(button, LV_OPA_COVER, 0);
    lv_obj_set_style_transition(button, &transition, 0);
    // Shrink a little when pressed. Changing the size is much cheaper to draw than scaling.
    lv_obj_set_style_transform_width(button, -4, LV_STATE_PRESSED);
    lv_obj_set_style_transform_height(button, -4, LV_STATE_PRESSED);
    lv_obj_set_style_opa(button, LV_OPA_70, LV_STATE_PRESSED);
    lv_obj_set_style_opa(button, LV_OPA_40, LV_STATE_DISABLED);
    if (on_click) {
        lv_obj_add_event_cb(button, on_click, LV_EVENT_CLICKED, user_data);
    }
    return button;
}

lv_obj_t *ui_icon_button(lv_obj_t *parent, const char *icon, int size, lv_event_cb_t on_click, void *user_data)
{
    lv_obj_t *button = button_base(parent, on_click, user_data);
    lv_obj_set_size(button, size, size);
    if (size < UI_TOUCH) {
        lv_obj_set_ext_click_area(button, (UI_TOUCH - size) / 2);
    }
    lv_obj_center(ui_icon(button, size >= UI_TOUCH ? &ui_font_icons_48 : &ui_font_icons_32, UI_TEXT, ""));
    ui_icon_button_set(button, icon, UI_SURFACE_2, UI_TEXT);
    return button;
}

void ui_icon_button_set(lv_obj_t *button, const char *icon, lv_color_t background, lv_color_t foreground)
{
    lv_obj_t *label = lv_obj_get_child(button, 0);
    lv_obj_set_style_bg_color(button, background, 0);
    lv_obj_set_style_text_color(label, foreground, 0);
    lv_label_set_text(label, icon);
}

lv_obj_t *ui_button(lv_obj_t *parent, const char *text, lv_color_t background, lv_color_t foreground,
                    lv_event_cb_t on_click, void *user_data)
{
    lv_obj_t *button = button_base(parent, on_click, user_data);
    lv_obj_set_size(button, LV_SIZE_CONTENT, UI_TOUCH);
    lv_obj_set_style_pad_hor(button, 2 * UI_GAP, 0);
    lv_obj_set_style_bg_color(button, background, 0);
    lv_obj_center(ui_text(button, &ui_font_headline, foreground, text));
    return button;
}

// ---- Glass ----

#define GLASS_BLUR 24

// LVGL can do this itself with lv_obj_set_style_blur_backdrop(), but version 9.6.1 then ignores the
// rounded corners. So blur here, just before the background is drawn.
static void on_glass_draw(lv_event_t *event)
{
    lv_obj_t *control = lv_event_get_target_obj(event);
    lv_draw_blur_dsc_t blur;
    lv_draw_blur_dsc_init(&blur);
    blur.blur_radius = GLASS_BLUR;
    blur.corner_radius = lv_obj_get_style_radius(control, LV_PART_MAIN);
    lv_area_t area;
    lv_obj_get_coords(control, &area);
    lv_area_increase(&area, lv_obj_get_style_transform_width(control, LV_PART_MAIN),
                     lv_obj_get_style_transform_height(control, LV_PART_MAIN));
    lv_draw_blur(lv_event_get_layer(event), &blur, &area);
}

void ui_glass(lv_obj_t *control)
{
    lv_obj_set_style_bg_opa(control, LV_OPA_50, 0);
    lv_obj_set_style_border_width(control, 2, 0);
    lv_obj_set_style_border_color(control, UI_TEXT, 0);
    lv_obj_set_style_border_opa(control, LV_OPA_20, 0);
    // Buttons have no knob, so this draws nothing. It makes LVGL redraw the whole control whenever
    // something behind it changes, because a blur cannot be updated in parts.
    lv_obj_set_style_blur_radius(control, GLASS_BLUR, LV_PART_KNOB);
    lv_obj_add_event_cb(control, on_glass_draw, LV_EVENT_DRAW_MAIN_BEGIN, NULL);
}

void ui_set_enabled(lv_obj_t *control, bool enabled)
{
    lv_obj_set_state(control, LV_STATE_DISABLED, !enabled);
}

// ---- Wheel ----

typedef struct {
    int min, step;
    ui_value_cb_t on_change;
    void *user_data;
} wheel_t;

static void on_wheel(lv_event_t *event)
{
    wheel_t *wheel = lv_event_get_user_data(event);
    if (lv_event_get_code(event) == LV_EVENT_DELETE) {
        lv_free(wheel);
    } else if (wheel->on_change) {
        int index = lv_roller_get_selected(lv_event_get_target_obj(event));
        wheel->on_change(wheel->min + index * wheel->step, wheel->user_data);
    }
}

lv_obj_t *ui_wheel(lv_obj_t *parent, int min, int max, int step, int value, const char *format,
                   ui_value_cb_t on_change, void *user_data)
{
    int count = (max - min) / step + 1;
    size_t size = count * 24;
    char *options = lv_malloc(size);
    wheel_t *wheel = lv_malloc(sizeof(*wheel));
    LV_ASSERT_MALLOC(options);
    LV_ASSERT_MALLOC(wheel);
    *wheel = (wheel_t){min, step, on_change, user_data};

    size_t used = 0;
    for (int i = 0; i < count && used < size; i++) {
        used += snprintf(options + used, size - used, "%s", i ? "\n" : "");
        used += snprintf(options + used, size - used, format, min + i * step);
    }

    lv_obj_t *roller = lv_roller_create(parent);
    lv_obj_remove_style_all(roller);
    lv_obj_set_style_text_font(roller, &ui_font_title, 0);
    lv_obj_set_style_text_color(roller, UI_TEXT_2, 0);
    lv_obj_set_style_text_align(roller, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_style_text_line_space(roller, 28, 0);
    lv_obj_set_style_pad_hor(roller, UI_GAP, 0);
    lv_obj_set_style_anim_duration(roller, UI_ANIM_MS, 0);
    lv_obj_set_style_text_font(roller, &ui_font_title, LV_PART_SELECTED);
    lv_obj_set_style_text_color(roller, UI_TEXT, LV_PART_SELECTED);
    lv_obj_set_style_bg_color(roller, UI_SURFACE_2, LV_PART_SELECTED);
    lv_obj_set_style_bg_opa(roller, LV_OPA_COVER, LV_PART_SELECTED);
    lv_obj_set_style_radius(roller, 20, LV_PART_SELECTED);
    lv_roller_set_options(roller, options, LV_ROLLER_MODE_NORMAL);
    lv_roller_set_visible_row_count(roller, 5);
    lv_free(options);

    int index = (LV_CLAMP(min, value, max) - min + step / 2) / step;
    lv_roller_set_selected(roller, LV_MIN(index, count - 1), LV_ANIM_OFF);
    lv_obj_add_event_cb(roller, on_wheel, LV_EVENT_VALUE_CHANGED, wheel);
    lv_obj_add_event_cb(roller, on_wheel, LV_EVENT_DELETE, wheel);
    return roller;
}

void ui_picker_push(const char *title, int min, int max, int step, int value, const char *format,
                    ui_value_cb_t on_change, void *user_data)
{
    lv_obj_t *content = ui_page_push(title);
    lv_obj_set_scrollable(content, false);
    lv_obj_set_width(ui_wheel(content, min, max, step, value, format, on_change, user_data), lv_pct(100));
}

// ---- Confirmation ----

typedef struct {
    void (*on_confirm)(void *);
    void *user_data;
} confirm_t;

static void on_confirm_event(lv_event_t *event)
{
    lv_obj_t *backdrop = lv_event_get_user_data(event);
    confirm_t *confirm = lv_obj_get_user_data(backdrop);
    if (lv_event_get_code(event) == LV_EVENT_DELETE) {
        lv_free(confirm);
        return;
    }
    confirm_t copy = *confirm;
    bool confirmed = lv_obj_get_index(lv_event_get_current_target_obj(event)) == 1;
    lv_obj_delete_async(backdrop);
    if (confirmed && copy.on_confirm) {
        copy.on_confirm(copy.user_data);
    }
}

// Without `on_confirm` there is only one button.
static void open_dialog(const char *title, const char *message, const char *action,
                        void (*on_confirm)(void *user_data), void *user_data)
{
    confirm_t *confirm = lv_malloc(sizeof(*confirm));
    LV_ASSERT_MALLOC(confirm);
    *confirm = (confirm_t){on_confirm, user_data};

    lv_obj_t *backdrop = lv_obj_create(lv_layer_top());
    lv_obj_remove_style_all(backdrop);
    lv_obj_set_size(backdrop, lv_pct(100), lv_pct(100));
    lv_obj_set_style_bg_color(backdrop, UI_BACKGROUND, 0);
    lv_obj_set_style_bg_opa(backdrop, LV_OPA_70, 0);
    lv_obj_set_user_data(backdrop, confirm);
    lv_obj_add_event_cb(backdrop, on_confirm_event, LV_EVENT_DELETE, backdrop);

    lv_obj_t *card = ui_box(backdrop);
    lv_obj_set_width(card, 480 - 2 * UI_EDGE);
    lv_obj_center(card);
    lv_obj_set_flex_flow(card, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_bg_color(card, UI_SURFACE, 0);
    lv_obj_set_style_bg_opa(card, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(card, 44, 0);
    lv_obj_set_style_pad_all(card, UI_MARGIN, 0);
    lv_obj_set_style_pad_row(card, UI_GAP, 0);

    const lv_font_t *fonts[] = {&ui_font_headline, &ui_font_caption};
    const char *texts[] = {title, message};
    for (int i = 0; i < 2; i++) {
        lv_obj_t *label = ui_text(card, fonts[i], i ? UI_TEXT_2 : UI_TEXT, texts[i]);
        lv_obj_set_width(label, lv_pct(100));
        lv_obj_set_style_text_align(label, LV_TEXT_ALIGN_CENTER, 0);
    }

    lv_obj_t *buttons = ui_box(card);
    lv_obj_set_width(buttons, lv_pct(100));
    lv_obj_set_flex_flow(buttons, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(buttons, UI_GAP, 0);
    lv_obj_set_style_pad_top(buttons, UI_GAP_S, 0);
    if (on_confirm) {
        lv_obj_set_flex_grow(ui_button(buttons, "Cancel", UI_SURFACE_3, UI_TEXT, on_confirm_event, backdrop), 1);
    }
    lv_obj_set_flex_grow(ui_button(buttons, action, on_confirm ? UI_RED : UI_SURFACE_3, UI_TEXT, on_confirm_event,
                                   backdrop), 1);
}

void ui_confirm(const char *title, const char *message, const char *action,
                void (*on_confirm)(void *user_data), void *user_data)
{
    open_dialog(title, message, action, on_confirm, user_data);
}

void ui_alert(const char *title, const char *message)
{
    open_dialog(title, message, "OK", NULL, NULL);
}
