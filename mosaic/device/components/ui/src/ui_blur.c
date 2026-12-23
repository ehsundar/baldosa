#include "ui_blur.h"

#define BLUR_RADIUS 24

// LVGL can do this itself with lv_obj_set_style_blur_backdrop(), but version 9.6.1 then ignores the
// rounded corners. So blur here, just before the background is drawn.
static void on_draw(lv_event_t *event)
{
    lv_obj_t *obj = lv_event_get_target_obj(event);
    lv_obj_t *scroller = lv_event_get_user_data(event);
    if (scroller && lv_obj_get_scroll_y(scroller) <= 0) {
        return;
    }
    lv_draw_blur_dsc_t blur;
    lv_draw_blur_dsc_init(&blur);
    blur.blur_radius = BLUR_RADIUS;
    blur.corner_radius = lv_obj_get_style_radius(obj, LV_PART_MAIN);
    lv_area_t area;
    lv_obj_get_coords(obj, &area);
    lv_area_increase(&area, lv_obj_get_style_transform_width(obj, LV_PART_MAIN),
                     lv_obj_get_style_transform_height(obj, LV_PART_MAIN));
    lv_draw_blur(lv_event_get_layer(event), &blur, &area);
}

void ui_blur_behind(lv_obj_t *obj, lv_obj_t *scroller)
{
    // The kit's boxes and buttons have no knob, so this draws nothing. It makes LVGL redraw all of
    // `obj` whenever something behind it changes, because a blur cannot be updated in parts.
    lv_obj_set_style_blur_radius(obj, BLUR_RADIUS, LV_PART_KNOB);
    lv_obj_add_event_cb(obj, on_draw, LV_EVENT_DRAW_MAIN_BEGIN, scroller);
}
