#include "power.h"

#include <stdio.h>
#include <stdlib.h>
#include "box_system.h"
#include "esp_log.h"
#include "idle.h"
#include "listen.h"
#include "runtime.h"
#include "system.h"
#include "update.h"

#define ASK_AFTER_MS (10 * 60 * 1000)
#define ANSWER_MS    (60 * 1000)
#define CHECK_MS     500
#define GOODBYE_MS   1000 // for the sound, and for what apps save when they close

static const char *TAG = "power";
static idle_t idle = {.ask_after_ms = ASK_AFTER_MS, .answer_ms = ANSWER_MS};
static lv_obj_t *question; // while it is on the screen
static bool leaving, trying; // trying: also with a cable, for ./dev send

static bool is_needed(void)
{
    if (box_screen_always_on() || box_screen_is_needed() || box_record_ms() > 0 || system_has_timer() || listen_is_busy()) {
        return true;
    }
    return (!trying && (box_power_is_external() || !box_battery_read().present)) || update_is_busy();
}

static void on_goodbye(lv_timer_t *timer)
{
    bool wanted = lv_timer_get_user_data(timer);
    leaving = idle.asked = false;
    if (wanted || (box_screen_idle_ms() >= GOODBYE_MS && !is_needed())) { // else somebody came at the last moment
        box_power_off();
    }
}

// `wanted`: the user has said so. Otherwise nobody has answered.
static void leave(void *wanted)
{
    if (leaving) {
        return;
    }
    leaving = true;
    ESP_LOGI(TAG, "switching off");
    box_sound_play(BOX_SOUND_DOWN);
    runtime_go_home(); // apps save when they close
    lv_timer_set_repeat_count(lv_timer_create(on_goodbye, GOODBYE_MS, wanted), 1);
}

static void on_question_deleted(lv_event_t *event) { question = NULL; }

static void ask(void)
{
    box_screen_wake();
    box_sound_play(BOX_SOUND_NOTICE);
    ui_offer("Stay on?", "Nobody has used mosaic for a while. It switches off in a minute. The middle button starts it again.",
             "Stay on", "Switch off", leave, &idle); // anything but NULL
    question = lv_obj_get_child(lv_layer_top(), -1);
    lv_obj_add_event_cb(question, on_question_deleted, LV_EVENT_DELETE, NULL);
}

static bool is_touched(void)
{
    for (lv_indev_t *indev = lv_indev_get_next(NULL); indev; indev = lv_indev_get_next(indev)) {
        if (lv_indev_get_state(indev) == LV_INDEV_STATE_PRESSED) {
            return true;
        }
    }
    return false;
}

static void on_check(lv_timer_t *timer)
{
    static uint32_t checked_at;
    uint32_t elapsed = lv_tick_elaps(checked_at);
    checked_at = lv_tick_get();
    if (leaving) {
        return;
    }
    uint32_t unused = box_screen_idle_ms();
    bool matters = idle.asked || unused >= idle.ask_after_ms; // finding out reads from the chips and the flash
    switch (idle_update(&idle, matters && is_needed(), unused, elapsed)) {
    case IDLE_ASK: ask(); break;
    case IDLE_OFF: leave(NULL); break;
    case IDLE_WAIT: break;
    }
    if (question && !idle.asked && !is_touched()) { // answered in another way than with its buttons
        lv_obj_delete(question);
    }
}

// "idle 5" asks after 5 seconds, also with a cable. "idle" goes back to normal.
static void on_command(const char *seconds)
{
    trying = atoi(seconds) > 0;
    idle.asked = false;
    idle.ask_after_ms = trying ? atoi(seconds) * 1000 : ASK_AFTER_MS;
    printf("asks after %u s, %s\n", (unsigned)(idle.ask_after_ms / 1000), is_needed() ? "but is needed now" : "if nobody uses it");
}

void power_init(void)
{
    lv_timer_create(on_check, CHECK_MS, NULL);
    box_console_add("idle", on_command);
}
