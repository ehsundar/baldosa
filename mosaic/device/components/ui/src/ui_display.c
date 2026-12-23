#include "ui.h"

// ---- Ring ----

lv_obj_t *ui_ring(lv_obj_t *parent, int diameter, int thickness, lv_color_t color)
{
    lv_obj_t *ring = lv_arc_create(parent);
    lv_obj_remove_style_all(ring);
    lv_obj_set_clickable(ring, false);
    lv_obj_set_size(ring, diameter, diameter);
    lv_arc_set_rotation(ring, 270);
    lv_arc_set_bg_angles(ring, 0, 360);
    lv_arc_set_range(ring, 0, 1000);
    lv_obj_set_style_arc_width(ring, thickness, 0);
    lv_obj_set_style_arc_width(ring, thickness, LV_PART_INDICATOR);
    lv_obj_set_style_arc_rounded(ring, true, LV_PART_INDICATOR);
    ui_ring_set_color(ring, color);
    return ring;
}

static void set_ring_value(void *ring, int32_t value)
{
    lv_arc_set_value(ring, value);
}

void ui_ring_set(lv_obj_t *ring, int permille, bool animate)
{
    if (animate) {
        lv_anim_t anim;
        lv_anim_init(&anim);
        lv_anim_set_var(&anim, ring);
        lv_anim_set_exec_cb(&anim, set_ring_value);
        lv_anim_set_values(&anim, lv_arc_get_value(ring), permille);
        lv_anim_set_duration(&anim, 2 * UI_ANIM_MS);
        lv_anim_set_path_cb(&anim, lv_anim_path_ease_in_out);
        lv_anim_start(&anim);
    } else if (lv_anim_get(ring, set_ring_value) == NULL && lv_arc_get_value(ring) != permille) {
        // A running animation wins; the next update after it catches up.
        lv_arc_set_value(ring, permille);
    }
}

void ui_ring_set_color(lv_obj_t *ring, lv_color_t color)
{
    lv_obj_set_style_arc_color(ring, lv_color_mix(color, UI_BACKGROUND, LV_OPA_20), 0);
    lv_obj_set_style_arc_color(ring, color, LV_PART_INDICATOR);
}

// ---- Dots ----

lv_obj_t *ui_dots(lv_obj_t *parent)
{
    lv_obj_t *dots = ui_box(parent);
    lv_obj_set_flex_flow(dots, LV_FLEX_FLOW_ROW);
    lv_obj_set_style_pad_column(dots, 12, 0);
    return dots;
}

void ui_dots_set(lv_obj_t *dots, int count, int filled, lv_color_t color)
{
    while ((int)lv_obj_get_child_count(dots) > count) {
        lv_obj_delete(lv_obj_get_child(dots, -1));
    }
    while ((int)lv_obj_get_child_count(dots) < count) {
        lv_obj_t *dot = ui_box(dots);
        lv_obj_set_size(dot, 14, 14);
        lv_obj_set_style_radius(dot, LV_RADIUS_CIRCLE, 0);
        lv_obj_set_style_bg_opa(dot, LV_OPA_COVER, 0);
    }
    for (int i = 0; i < count; i++) {
        lv_obj_set_style_bg_color(lv_obj_get_child(dots, i), i < filled ? color : UI_SURFACE_3, 0);
    }
}

// ---- Bars ----

lv_obj_t *ui_bars(lv_obj_t *parent, int height, int count, const int *values, const char *const *labels,
                  int highlight, lv_color_t color)
{
    int max = 1;
    for (int i = 0; i < count; i++) {
        max = LV_MAX(max, values[i]);
    }

    int label_height = lv_font_get_line_height(&ui_font_caption) + UI_GAP_S;
    lv_obj_t *bars = ui_box(parent);
    lv_obj_set_size(bars, lv_pct(100), height);
    lv_obj_set_flex_flow(bars, LV_FLEX_FLOW_ROW);
    for (int i = 0; i < count; i++) {
        lv_obj_t *column = ui_box(bars);
        lv_obj_set_height(column, lv_pct(100));
        lv_obj_set_flex_grow(column, 1);

        lv_obj_t *bar = ui_box(column);
        int bar_height = values[i] * (height - label_height) / max;
        lv_obj_set_size(bar, 28, LV_MAX(bar_height, 6)); // a stub keeps empty days visible
        lv_obj_set_style_radius(bar, 8, 0);
        lv_obj_set_style_bg_opa(bar, LV_OPA_COVER, 0);
        lv_obj_set_style_bg_color(bar, values[i] == 0 ? UI_SURFACE_3
                                       : i == highlight ? color
                                       : lv_color_mix(color, UI_BACKGROUND, LV_OPA_50), 0);
        lv_obj_align(bar, LV_ALIGN_BOTTOM_MID, 0, -label_height);

        lv_obj_t *label = ui_text(column, &ui_font_caption, i == highlight ? UI_TEXT : UI_TEXT_2, labels[i]);
        lv_obj_align(label, LV_ALIGN_BOTTOM_MID, 0, 0);
    }
    return bars;
}
