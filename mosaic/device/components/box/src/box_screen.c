#include "box_private.h"

#include "bsp/esp-bsp.h"

#define DIM_AFTER_MS (30 * 1000)
#define OFF_AFTER_MS (2 * 60 * 1000)
#define FADE_MS      300

typedef enum { AWAKE, DIMMED, OFF } state_t;

static state_t state;
static int brightness;
static bool always_on, keep_on, stay_dim;
static bool asleep; // on request, since
static uint32_t slept_at;
static lv_obj_t *shield; // covers everything while off, so that the waking touch presses nothing

static void apply_brightness(void *unused, int32_t percent)
{
    bsp_display_brightness_set(percent);
}

static void fade_to(int percent)
{
    lv_anim_t anim;
    lv_anim_init(&anim);
    lv_anim_set_var(&anim, &brightness); // any fixed address, so that a new fade replaces the old one
    lv_anim_set_exec_cb(&anim, apply_brightness);
    lv_anim_set_values(&anim, bsp_display_brightness_get(), percent);
    lv_anim_set_duration(&anim, FADE_MS);
    lv_anim_start(&anim);
}

static void enter(state_t next)
{
    if (next == state) {
        return;
    }
    state = next;
    if (next == OFF) {
        lv_obj_set_hidden(shield, false);
    }
    fade_to(next == AWAKE ? brightness : next == DIMMED ? LV_MAX(brightness / 4, 5) : 0);
}

static void on_check(lv_timer_t *timer)
{
    uint32_t idle = lv_display_get_inactive_time(NULL);
    asleep = asleep && idle >= lv_tick_elaps(slept_at); // until something happens
    if (asleep) {
        enter(OFF);
    } else if (idle < DIM_AFTER_MS) {
        enter(AWAKE);
    } else if (idle < OFF_AFTER_MS || always_on || keep_on || stay_dim) {
        enter(DIMMED);
    } else {
        enter(OFF);
    }
}

static void on_shield_released(lv_event_t *event)
{
    lv_obj_set_hidden(shield, true);
}

void box_screen_init(void)
{
    brightness = LV_CLAMP(10, box_shared_get_int("brightness", 80), 100);
    always_on = box_shared_get_int("always_on", false);
    bsp_display_brightness_set(brightness);

    shield = lv_obj_create(lv_layer_sys());
    lv_obj_remove_style_all(shield);
    lv_obj_set_size(shield, lv_pct(100), lv_pct(100));
    lv_obj_set_hidden(shield, true);
    lv_obj_add_event_cb(shield, on_shield_released, LV_EVENT_RELEASED, NULL);
    lv_timer_create(on_check, 100, NULL);
}

bool box_screen_is_off(void)
{
    return !lv_obj_is_hidden(shield);
}

bool box_screen_is_on(void) { return !box_screen_is_off(); }

void box_screen_keep_on(bool on)
{
    keep_on = on;
}

void box_screen_stay_dim(bool on) { stay_dim = on; }

bool box_screen_is_needed(void) { return keep_on || stay_dim; }

void box_screen_wake(void)
{
    asleep = false;
    lv_display_trigger_activity(NULL);
    lv_obj_set_hidden(shield, true);
    enter(AWAKE);
}

void box_screen_sleep(void)
{
    asleep = true;
    slept_at = lv_tick_get();
    enter(OFF);
}

uint32_t box_screen_idle_ms(void)
{
    return lv_display_get_inactive_time(NULL);
}

int box_screen_brightness(void)
{
    return brightness;
}

void box_screen_set_brightness(int percent, bool save)
{
    brightness = percent;
    bsp_display_brightness_set(percent);
    if (save) {
        box_shared_set_int("brightness", percent);
    }
}

bool box_screen_always_on(void)
{
    return always_on;
}

void box_screen_set_always_on(bool on)
{
    always_on = on;
    box_shared_set_int("always_on", on);
}
