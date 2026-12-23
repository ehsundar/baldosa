#include "ui.h"

lv_obj_t *ui_group(lv_obj_t *parent, const char *header)
{
    lv_obj_t *section = ui_box(parent);
    lv_obj_set_width(section, lv_pct(100));
    lv_obj_set_flex_flow(section, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(section, UI_GAP_S, 0);
    if (header) {
        lv_obj_set_style_pad_left(ui_text(section, &ui_font_caption, UI_TEXT_2, header), UI_MARGIN, 0);
    }

    lv_obj_t *card = ui_box(section);
    lv_obj_set_width(card, lv_pct(100));
    lv_obj_set_flex_flow(card, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_bg_color(card, UI_SURFACE, 0);
    lv_obj_set_style_bg_opa(card, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(card, UI_RADIUS, 0);
    return card;
}

static lv_obj_t *row_base(lv_obj_t *group)
{
    if (lv_obj_get_child_count(group) > 0) {
        lv_obj_t *line = ui_box(group);
        lv_obj_set_size(line, lv_pct(100), 2);
        lv_obj_set_style_margin_left(line, UI_MARGIN, 0);
        lv_obj_set_style_bg_color(line, UI_SURFACE_2, 0);
        lv_obj_set_style_bg_opa(line, LV_OPA_COVER, 0);
        lv_obj_set_width(line, 480 - 3 * UI_MARGIN);
    }
    lv_obj_t *row = ui_box(group);
    lv_obj_set_size(row, lv_pct(100), UI_TOUCH);
    lv_obj_set_flex_flow(row, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(row, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_hor(row, UI_MARGIN, 0);
    lv_obj_set_style_pad_column(row, UI_GAP_S, 0);
    return row;
}

static void make_tappable(lv_obj_t *row, lv_event_cb_t on_click, void *user_data)
{
    lv_obj_set_clickable(row, true);
    lv_obj_set_style_radius(row, UI_RADIUS, 0);
    lv_obj_set_style_bg_color(row, UI_SURFACE_2, LV_STATE_PRESSED);
    lv_obj_set_style_bg_opa(row, LV_OPA_COVER, LV_STATE_PRESSED);
    lv_obj_add_event_cb(row, on_click, LV_EVENT_CLICKED, user_data);
}

static lv_obj_t *row_label(lv_obj_t *row, const char *text)
{
    lv_obj_t *label = ui_text(row, &ui_font_body, UI_TEXT, text);
    lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_DOTS);
    lv_obj_set_height(label, lv_font_get_line_height(&ui_font_body));
    lv_obj_set_flex_grow(label, 1);
    return label;
}

lv_obj_t *ui_row(lv_obj_t *group, const char *label, const char *value, lv_event_cb_t on_click, void *user_data)
{
    lv_obj_t *row = row_base(group);
    row_label(row, label);
    lv_obj_set_user_data(row, ui_text(row, &ui_font_body, UI_TEXT_2, value ? value : ""));
    if (on_click) {
        ui_icon(row, &ui_font_icons_32, UI_SURFACE_3, UI_ICON_FORWARD);
        make_tappable(row, on_click, user_data);
    }
    return row;
}

lv_obj_t *ui_row_box(lv_obj_t *group, lv_event_cb_t on_click, void *user_data)
{
    lv_obj_t *row = row_base(group);
    lv_obj_set_height(row, LV_SIZE_CONTENT);
    // A minimum height would leave short content at the top, so something invisible keeps the row open
    lv_obj_t *strut = ui_box(row);
    lv_obj_set_size(strut, 0, UI_TOUCH - 2 * UI_GAP_S);
    lv_obj_set_style_margin_right(strut, -UI_GAP, 0);
    lv_obj_set_style_pad_ver(row, UI_GAP_S, 0);
    lv_obj_set_style_pad_column(row, UI_GAP, 0);
    if (on_click) {
        make_tappable(row, on_click, user_data);
    }
    return row;
}

void ui_row_set_value(lv_obj_t *row, const char *value)
{
    lv_label_set_text(lv_obj_get_user_data(row), value);
}

// ---- Rows with a control ----

typedef struct {
    ui_value_cb_t on_change, on_release;
    void *user_data;
} control_t;

static control_t *control_new(ui_value_cb_t on_change, ui_value_cb_t on_release, void *user_data)
{
    control_t *control = lv_malloc(sizeof(*control));
    LV_ASSERT_MALLOC(control);
    *control = (control_t){on_change, on_release, user_data};
    return control;
}

static void on_control_deleted(lv_event_t *event)
{
    lv_free(lv_event_get_user_data(event));
}

static void on_switch(lv_event_t *event)
{
    control_t *control = lv_event_get_user_data(event);
    control->on_change(lv_obj_has_state(lv_event_get_target_obj(event), LV_STATE_CHECKED), control->user_data);
}

static void on_switch_row(lv_event_t *event)
{
    lv_obj_t *toggle = lv_event_get_user_data(event);
    lv_obj_set_state(toggle, LV_STATE_CHECKED, !lv_obj_has_state(toggle, LV_STATE_CHECKED));
    lv_obj_send_event(toggle, LV_EVENT_VALUE_CHANGED, NULL);
}

lv_obj_t *ui_row_switch(lv_obj_t *group, const char *label, bool on, ui_value_cb_t on_change, void *user_data)
{
    lv_obj_t *row = row_base(group);
    row_label(row, label);

    lv_obj_t *toggle = lv_switch_create(row);
    lv_obj_remove_style_all(toggle);
    lv_obj_set_clickable(toggle, false); // the whole row is the touch target
    lv_obj_set_size(toggle, 92, 54);
    lv_obj_set_style_anim_duration(toggle, UI_ANIM_MS, 0);
    lv_obj_set_style_radius(toggle, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(toggle, UI_SURFACE_3, 0);
    lv_obj_set_style_bg_opa(toggle, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(toggle, LV_RADIUS_CIRCLE, LV_PART_INDICATOR);
    lv_obj_set_style_bg_color(toggle, UI_GREEN, LV_PART_INDICATOR | LV_STATE_CHECKED);
    lv_obj_set_style_bg_opa(toggle, LV_OPA_COVER, LV_PART_INDICATOR | LV_STATE_CHECKED);
    lv_obj_set_style_radius(toggle, LV_RADIUS_CIRCLE, LV_PART_KNOB);
    lv_obj_set_style_bg_color(toggle, UI_TEXT, LV_PART_KNOB);
    lv_obj_set_style_bg_opa(toggle, LV_OPA_COVER, LV_PART_KNOB);
    lv_obj_set_style_pad_all(toggle, -4, LV_PART_KNOB);
    lv_obj_set_state(toggle, LV_STATE_CHECKED, on);

    control_t *control = control_new(on_change, NULL, user_data);
    lv_obj_add_event_cb(toggle, on_switch, LV_EVENT_VALUE_CHANGED, control);
    lv_obj_add_event_cb(toggle, on_control_deleted, LV_EVENT_DELETE, control);
    make_tappable(row, on_switch_row, toggle);
    return row;
}

static void on_slider(lv_event_t *event)
{
    control_t *control = lv_event_get_user_data(event);
    ui_value_cb_t callback = lv_event_get_code(event) == LV_EVENT_VALUE_CHANGED ? control->on_change
                                                                                : control->on_release;
    if (callback) {
        callback(lv_slider_get_value(lv_event_get_target_obj(event)), control->user_data);
    }
}

lv_obj_t *ui_row_slider(lv_obj_t *group, const char *icon, int min, int max, int value,
                        ui_value_cb_t on_change, ui_value_cb_t on_release, void *user_data)
{
    lv_obj_t *row = row_base(group);
    lv_obj_set_style_pad_column(row, UI_GAP, 0);
    ui_icon(row, &ui_font_icons_32, UI_TEXT_2, icon);

    lv_obj_t *slider = lv_slider_create(row);
    lv_obj_remove_style_all(slider);
    lv_obj_set_gesture_bubble(slider, false); // dragging it must not go back a page
    lv_obj_set_height(slider, 44);
    lv_obj_set_flex_grow(slider, 1);
    lv_obj_set_ext_click_area(slider, (UI_TOUCH - 44) / 2);
    lv_obj_set_style_radius(slider, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_clip_corner(slider, true, 0);
    lv_obj_set_style_bg_color(slider, UI_SURFACE_3, 0);
    lv_obj_set_style_bg_opa(slider, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_color(slider, UI_TEXT, LV_PART_INDICATOR);
    lv_obj_set_style_bg_opa(slider, LV_OPA_COVER, LV_PART_INDICATOR);
    lv_obj_set_style_radius(slider, LV_RADIUS_CIRCLE, LV_PART_INDICATOR);
    lv_slider_set_range(slider, min, max);
    lv_slider_set_value(slider, value, LV_ANIM_OFF);

    control_t *control = control_new(on_change, on_release, user_data);
    lv_obj_add_event_cb(slider, on_slider, LV_EVENT_VALUE_CHANGED, control);
    lv_obj_add_event_cb(slider, on_slider, LV_EVENT_RELEASED, control);
    lv_obj_add_event_cb(slider, on_control_deleted, LV_EVENT_DELETE, control);
    return row;
}

lv_obj_t *ui_row_action(lv_obj_t *group, const char *label, lv_color_t color, lv_event_cb_t on_click, void *user_data)
{
    lv_obj_t *row = row_base(group);
    lv_obj_t *text = row_label(row, label);
    lv_obj_set_style_text_color(text, color, 0);
    lv_obj_set_style_text_align(text, LV_TEXT_ALIGN_CENTER, 0);
    make_tappable(row, on_click, user_data);
    return row;
}
