// The gesture for leaving an app: swipe up from the bottom edge, as on an iPhone.
#include "box_private.h"

#define EDGE     40 // the swipe has to begin this close to the bottom
#define DISTANCE 90
#define BAR_MS   3000

static void (*on_home)(void);
static lv_obj_t *bar;
static lv_timer_t *hide_timer;

// Runs outside the event below, because it deletes the objects that are still handling the touch.
static void leave(void *indev)
{
    lv_indev_reset(indev, NULL);    // forget what was touched
    lv_indev_wait_release(indev);   // and press nothing on the next screen
    if (on_home) {
        on_home();
    }
}

static lv_indev_t *swiping; // touched at the bottom edge and still a candidate
static lv_point_t start;

static void check(void)
{
    if (swiping == NULL) {
        return;
    }
    lv_point_t point;
    lv_indev_get_point(swiping, &point);
    if (start.y - point.y >= DISTANCE && start.y - point.y > 2 * LV_ABS(point.x - start.x)) {
        lv_async_call(leave, swiping);
        swiping = NULL;
    }
}

// The start comes from an event, because the timer may be too late for it while the screen is busy.
static void on_touch(lv_event_t *event)
{
    lv_indev_t *indev = lv_event_get_current_target(event);
    if (lv_event_get_code(event) == LV_EVENT_PRESSED) {
        lv_indev_get_point(indev, &start);
        swiping = start.y >= 480 - EDGE && !box_screen_is_off() ? indev : NULL;
    } else {
        check(); // a quick swipe can end before the timer sees it
        swiping = NULL;
    }
}

static void on_timer(lv_timer_t *timer) { check(); }

static void on_hide(lv_timer_t *timer)
{
    lv_obj_set_hidden(bar, true);
    lv_timer_pause(timer);
}

void box_home_init(void)
{
    bar = ui_box(lv_layer_sys());
    lv_obj_set_size(bar, 130, 6);
    lv_obj_align(bar, LV_ALIGN_BOTTOM_MID, 0, -5);
    lv_obj_set_style_radius(bar, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(bar, UI_TEXT_2, 0);
    lv_obj_set_style_bg_opa(bar, LV_OPA_COVER, 0);
    lv_obj_set_hidden(bar, true);
    for (lv_indev_t *indev = lv_indev_get_next(NULL); indev; indev = lv_indev_get_next(indev)) {
        lv_indev_add_event_cb(indev, on_touch, LV_EVENT_PRESSED, NULL);
        lv_indev_add_event_cb(indev, on_touch, LV_EVENT_RELEASED, NULL);
    }
    lv_timer_create(on_timer, 15, NULL);
    hide_timer = lv_timer_create(on_hide, BAR_MS, NULL);
}

void box_home_set(void (*callback)(void))
{
    on_home = callback;
}

void box_home_show_bar(bool show)
{
    lv_obj_set_hidden(bar, !show);
    lv_timer_reset(hide_timer);
    lv_timer_resume(hide_timer);
}
