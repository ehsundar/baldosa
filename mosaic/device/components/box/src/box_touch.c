// Lifting the finger outside a button cancels the click, as on an iPhone. LVGL itself clicks whatever
// was touched first, no matter where the finger ends up. Handling it at the touch input covers every
// clickable object, in the system and in all apps.
#include "box_private.h"

static bool is_on(lv_indev_t *indev, lv_obj_t *object)
{
    lv_point_t point;
    lv_indev_get_point(indev, &point);
    return lv_obj_hit_test(object, &point); // includes the extended touch area of small buttons
}

// Shows whether lifting the finger now would click.
static void on_pressing(lv_event_t *event)
{
    lv_indev_t *indev = lv_event_get_indev(event);
    lv_obj_t *object = lv_event_get_current_target_obj(event);
    if (lv_indev_get_scroll_obj(indev) == NULL) { // scrolling already cancels the click
        lv_obj_set_state(object, LV_STATE_PRESSED, is_on(indev, object));
    }
}

// The input gets these events before the touched object does.
static void on_touch(lv_event_t *event)
{
    lv_indev_t *indev = lv_event_get_current_target(event);
    lv_obj_t *object = lv_event_get_param(event);
    if (object == NULL) {
        return;
    }
    if (lv_event_get_code(event) == LV_EVENT_PRESSED) {
        lv_obj_remove_event_cb(object, on_pressing); // from the previous touch
        lv_obj_add_event_cb(object, on_pressing, LV_EVENT_PRESSING, NULL);
    } else if (!is_on(indev, object)) {
        lv_indev_stop_processing(indev); // the object does not get this event
    }
}

void box_touch_init(void)
{
    const lv_event_code_t codes[] = {LV_EVENT_PRESSED, LV_EVENT_SHORT_CLICKED, LV_EVENT_CLICKED,
                                     LV_EVENT_LONG_PRESSED, LV_EVENT_LONG_PRESSED_REPEAT};
    for (lv_indev_t *indev = lv_indev_get_next(NULL); indev; indev = lv_indev_get_next(indev)) {
        for (int i = 0; i < sizeof(codes) / sizeof(codes[0]); i++) {
            lv_indev_add_event_cb(indev, on_touch, codes[i], NULL);
        }
    }
}
