// Everything an app can find out about the device: a ball that rolls when it is tilted, how loud it is, and the last event.
#include <stdio.h>
#include "box.h"

#define BALL 56

static lv_obj_t *ball, *event_label, *level_label;
static float x, y, vx, vy;

static void on_event(box_event_t event)
{
    static const char *const names[] = {
        [BOX_EVENT_TURNED] = "Turned",         [BOX_EVENT_SHAKEN] = "Shaken",
        [BOX_EVENT_FACE_DOWN] = "Face down",   [BOX_EVENT_FACE_UP] = "Face up",
        [BOX_EVENT_LOUD] = "Loud",             [BOX_EVENT_PLUGGED_IN] = "Plugged in",
        [BOX_EVENT_UNPLUGGED] = "Unplugged",   [BOX_EVENT_BATTERY_LOW] = "Battery low",
        [BOX_EVENT_ONLINE] = "Online",         [BOX_EVENT_OFFLINE] = "Offline",
        [BOX_EVENT_SCREEN_ON] = "Screen on",   [BOX_EVENT_SCREEN_OFF] = "Screen off",
    };
    printf("event: %s\n", names[event]);
    lv_label_set_text(event_label, names[event]);
    if (event == BOX_EVENT_SHAKEN) {
        box_sound_notes("C5 E5 G5 C6:3", 120);
    }
}

static void roll(float *at, float *speed, float force)
{
    float edge = 240 - BALL / 2;
    *speed = (*speed + force) * 0.98f;
    *at += *speed;
    if (*at < -edge || *at > edge) {
        *at = *at < 0 ? -edge : edge;
        *speed *= -0.5f;
    }
}

static void on_frame(lv_timer_t *timer)
{
    box_motion_t motion = box_motion_read();
    roll(&x, &vx, -motion.x); // at rest 1 g points up, and the ball falls down
    roll(&y, &vy, motion.y);
    lv_obj_align(ball, LV_ALIGN_CENTER, x, y);
    lv_label_set_text_fmt(level_label, "Noise %d", box_microphone_level());
}

static void on_melody(lv_event_t *event) { box_sound_notes("E5 D#5 E5 D#5 E5 B4 D5 C5 A4:3", 180); }

void app_main(void)
{
    lv_obj_t *screen = ui_screen();
    event_label = ui_text(screen, &ui_font_title, UI_TEXT, box_has(BOX_PART_MOTION) ? "Move me" : "No motion sensor");
    lv_obj_align(event_label, LV_ALIGN_CENTER, 0, -90);
    level_label = ui_text(screen, &ui_font_body, UI_TEXT_2, "");
    lv_obj_align(level_label, LV_ALIGN_CENTER, 0, -36);
    lv_obj_align(ui_button(screen, "Melody", UI_BLUE, UI_TEXT, on_melody, NULL), LV_ALIGN_CENTER, 0, 50);
    ball = ui_box(screen);
    lv_obj_set_size(ball, BALL, BALL);
    lv_obj_set_style_radius(ball, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(ball, UI_ORANGE, 0);
    lv_obj_set_style_bg_opa(ball, LV_OPA_COVER, 0);
    lv_obj_set_clickable(ball, false);
    lv_timer_create(on_frame, 20, NULL);
    box_event_set(on_event);
    box_microphone_listen(true);
    ui_nav_root(screen);
}
