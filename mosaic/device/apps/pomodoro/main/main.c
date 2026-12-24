// Pomodoro. The rules are in pomodoro.c, the screens in app.json, and this connects them to the device.
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include "box.h"
#include "history.h"
#include "pomodoro.h"

#define FILE_NAME "pomodoro.bin"
#define FORMAT    1 // of saved_t. Another one is not read
#define AHEAD     8 // alarms for phases that follow by themselves
#define DAY_MS    (24 * 3600 * 1000LL)

typedef struct {
    int32_t format;
    pomo_t pomo;
    history_t history;
} saved_t;

static saved_t state;
static pomo_t *const pomo = &state.pomo;

static int64_t now_ms(void)
{
    struct timeval now;
    gettimeofday(&now, NULL);
    return now.tv_sec * 1000LL + now.tv_usec / 1000;
}

// ---- Alarms: they ring when the app is closed, too ----

static void set_alarms(void)
{
    box_alarm_clear();
    pomo_t later = *pomo;
    for (int i = 0; i < AHEAD && later.status == POMO_RUNNING; i++) {
        bool focus = later.phase == POMO_FOCUS;
        int64_t end = later.end_ms;
        pomo_tick(&later, end);
        bool goes_on = later.status == POMO_RUNNING;
        box_alarm_add(end - now_ms(), focus ? "Well done" : "Break is over",
                      !focus                             ? (goes_on ? "The next focus has begun." : "Turn me to focus again.")
                      : later.phase == POMO_LONG_BREAK ? (goes_on ? "Your long break has begun." : "Time for a long break.")
                                                         : (goes_on ? "Your break has begun." : "Time for a short break."),
                      focus ? BOX_SOUND_DOWN : BOX_SOUND_UP);
    }
}

// ---- State ----

// After every change
static void changed(void)
{
    set_alarms();
    box_file_save(FILE_NAME, &state, sizeof(state));
    box_screen_keep_on(pomo->status == POMO_RUNNING);
    box_screens_refresh();
}

static void record(int64_t at_ms, int64_t length_ms, int sessions)
{
    if (box_clock_is_set()) { // else there is no day to count for
        history_add(&state.history, at_ms / DAY_MS, length_ms / 1000, sessions);
    }
}

// Whatever has ended since the last time, perhaps while the app was closed
static bool catch_up(void)
{
    bool any = false;
    for (;;) {
        pomo_t before = *pomo;
        if (!pomo_tick(pomo, now_ms())) {
            return any;
        }
        any = true;
        if (before.phase == POMO_FOCUS) {
            record(before.end_ms, before.total_ms, 1);
        }
    }
}

static void load(void)
{
    static const pomo_config_t config = {.minutes = {25, 5, 15}, .cycle = 4, .auto_break = true};
    size_t size;
    saved_t *saved = box_file_load(FILE_NAME, &size);
    if (saved && size == sizeof(state) && saved->format == FORMAT) {
        state = *saved;
        pomo_check(pomo, now_ms());
    } else {
        state.format = FORMAT;
        pomo_init(pomo, &config);
    }
    free(saved);
}

// ---- What the user does ----

static void skip(void)
{
    if (pomo->phase == POMO_FOCUS && pomo->status != POMO_READY) {
        record(now_ms(), pomo->total_ms - pomo_remaining_ms(pomo, now_ms()), 0);
    }
    pomo_skip(pomo, now_ms());
}

static void take_settings(const box_values_t *form)
{
    pomo_config_t *config = &pomo->config;
    config->minutes[POMO_FOCUS] = LV_CLAMP(1, box_get_int(form, "focus", config->minutes[POMO_FOCUS]), 90);
    config->minutes[POMO_SHORT_BREAK] = LV_CLAMP(1, box_get_int(form, "short", config->minutes[POMO_SHORT_BREAK]), 30);
    config->minutes[POMO_LONG_BREAK] = LV_CLAMP(1, box_get_int(form, "long", config->minutes[POMO_LONG_BREAK]), 60);
    config->cycle = LV_CLAMP(2, box_get_int(form, "cycle", config->cycle), 8);
    config->auto_break = box_get_bool(form, "auto_break", config->auto_break);
    config->auto_focus = box_get_bool(form, "auto_focus", config->auto_focus);
    pomo_config_changed(pomo);
}

static void on_action(const char *name, const box_values_t *params)
{
    if (strcmp(name, "toggle") == 0) {
        pomo_toggle(pomo, now_ms());
    } else if (strcmp(name, "reset") == 0) {
        pomo_reset(pomo);
    } else if (strcmp(name, "skip") == 0) {
        skip();
    } else if (strcmp(name, "settings") == 0) {
        take_settings(params);
    } else if (strcmp(name, "restart") == 0) {
        pomo_restart_cycle(pomo);
        ui_nav_pop(); // back to the timer
    }
    changed();
}

// Turning the device starts the timer, or goes on with it. Pausing takes a button, so that moving it by accident does no harm.
static void on_event(box_event_t event)
{
    if (event == BOX_EVENT_TURNED && pomo->status != POMO_RUNNING) {
        pomo_toggle(pomo, now_ms());
        box_screen_wake();
        box_sound_play(BOX_SOUND_TICK);
        changed();
    }
}

static void on_tick(lv_timer_t *timer)
{
    static int shown;
    int left = (pomo_remaining_ms(pomo, now_ms()) + 999) / 1000;
    pomo_status_t before = pomo->status;
    pomo_check(pomo, now_ms()); // the clock may have been set back
    if (catch_up() || pomo->status != before) {
        changed(); // the alarm makes the sound
    } else if (left != shown) {
        box_screens_refresh();
    }
    shown = left;
}

// ---- What the screens show ----

static void fill_week(box_values_t *values)
{
    static const char *const names[] = {"Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"};
    int today = box_clock_day(), weekday = box_clock_now().tm_wday, most = 1, total = 0;
    box_values_t *days = box_put_list(values, "days");
    for (int ago = 0; ago < HISTORY_DAYS; ago++) {
        int minutes = history_get(&state.history, today - ago).seconds / 60;
        box_values_t *day = box_add_item(days);
        box_put_text(day, "name", ago == 0 ? "Today" : ago == 1 ? "Yesterday" : names[(weekday - ago + 7) % 7]);
        box_put_int(day, "minutes", minutes);
        most = LV_MAX(most, minutes);
        total += minutes;
    }
    box_put_int(values, "most", most);
    box_put_int(values, "sessions", history_get(&state.history, today).sessions);
    box_put_bool(values, "any", total > 0 && box_clock_is_set());
}

static void fill(box_values_t *values)
{
    static const char *const phases[] = {"Focus", "Short break", "Long break"};
    static const char *const tones[] = {"danger", "positive", "info"};
    static const char *const buttons[] = {[POMO_READY] = "Start", [POMO_RUNNING] = "Pause", [POMO_PAUSED] = "Continue"};
    int left = (pomo_remaining_ms(pomo, now_ms()) + 999) / 1000;
    char time[24];
    snprintf(time, sizeof(time), "%d:%02d", left / 60, left % 60);
    box_put_text(values, "time", time);
    box_put_int(values, "left", left);
    box_put_int(values, "total", pomo->total_ms / 1000);
    box_put_text(values, "phase", pomo->status == POMO_PAUSED ? "Paused" : phases[pomo->phase]);
    box_put_text(values, "tone", tones[pomo->phase]);
    box_put_text(values, "button", buttons[pomo->status]);
    box_put_bool(values, "begun", pomo->status != POMO_READY);
    box_put_int(values, "completed", pomo->completed);
    box_put_int(values, "focus", pomo->config.minutes[POMO_FOCUS]);
    box_put_int(values, "short", pomo->config.minutes[POMO_SHORT_BREAK]);
    box_put_int(values, "long", pomo->config.minutes[POMO_LONG_BREAK]);
    box_put_int(values, "cycle", pomo->config.cycle);
    box_put_bool(values, "auto_break", pomo->config.auto_break);
    box_put_bool(values, "auto_focus", pomo->config.auto_focus);
    fill_week(values);
}

// ---- For testing: ./dev send "ff 1490" state ----

static void on_fast_forward(const char *args)
{
    pomo->end_ms -= atoi(args) * 1000LL;
    changed();
}

static void on_state(const char *args)
{
    printf("phase %d, status %d, completed %d of %d, %d s left, %d sessions today\n", pomo->phase, pomo->status,
           pomo->completed, pomo->config.cycle, (int)(pomo_remaining_ms(pomo, now_ms()) / 1000),
           (int)history_get(&state.history, box_clock_day()).sessions);
}

void app_main(void)
{
    static const box_screens_t screens = {fill, on_action};
    load();
    catch_up();
    box_screens_open(&screens);
    changed();
    box_event_set(on_event);
    lv_timer_create(on_tick, 200, NULL);
    box_console_add("ff", on_fast_forward);
    box_console_add("state", on_state);
}
