#include "focus.h"

#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include "box.h"
#include "esp_random.h"
#include "sync.h"

#define FILE_NAME "focus.bin"
#define FORMAT    1
#define WORTH_S   30 // less is not written down
#define DAY_MS    (24 * 3600 * 1000LL)

static struct {
    int32_t format;
    pomo_t pomo;
    int32_t task; // 0 if there is none
    char title[sizeof(((task_t *)0)->title)];
    int64_t run_left_ms; // of the timer when this stretch of work began
} state;

pomo_t *const pomo = &state.pomo;

static int64_t now_ms(void)
{
    struct timeval now;
    gettimeofday(&now, NULL);
    return now.tv_sec * 1000LL + now.tv_usec / 1000;
}

// ---- Writing down ----

static void make_id(char id[37])
{
    uint32_t r[4] = {esp_random(), esp_random(), esp_random(), esp_random()};
    snprintf(id, 37, "%08x-%04x-4%03x-%04x-%04x%08x", (unsigned)r[0], (unsigned)(r[1] >> 16), (unsigned)(r[1] & 0xFFF),
             (unsigned)(0x8000 | (r[2] >> 16 & 0x3FFF)), (unsigned)(r[2] & 0xFFFF), (unsigned)r[3]);
}

// The work that ended at `end_ms`, on the device's clock, with so much left on the timer
static void write_down(int64_t end_ms, int64_t left_ms)
{
    int seconds = (state.run_left_ms - left_ms) / 1000;
    if (state.task == 0 || seconds < WORTH_S) {
        return;
    }
    int64_t utc = box_clock_utc(), ago = (now_ms() - end_ms) / 1000;
    change_t change = {
        .kind = CHANGE_FOCUS,
        .task = state.task,
        .value = seconds,
        .day = end_ms / DAY_MS,
        .started = (utc ? utc : now_ms() / 1000) - ago - seconds,
    };
    make_id(change.id);
    sync_change(change);
}

static bool is_working(void) { return pomo->status == POMO_RUNNING && pomo->phase == POMO_FOCUS; }

// ---- After every change ----

static void set_alarms(void)
{
    box_alarm_clear();
    pomo_t later = *pomo;
    while (later.status == POMO_RUNNING) { // the break may follow by itself, but no focus does
        bool focus = later.phase == POMO_FOCUS;
        int64_t end = later.end_ms;
        pomo_tick(&later, end);
        box_alarm_add(end - now_ms(), focus ? "Well done" : "Break is over",
                      !focus                                  ? "Turn me to go on."
                      : later.status == POMO_RUNNING ? "Your break has begun."
                                                              : "Time for a break.",
                      focus ? BOX_SOUND_DOWN : BOX_SOUND_UP);
    }
}

static void changed(void)
{
    set_alarms();
    box_file_save(FILE_NAME, &state, sizeof(state));
    box_screen_keep_on(pomo->status == POMO_RUNNING);
    box_screens_refresh();
}

// ---- What the user does ----

void focus_on(int task)
{
    const task_t *found = board_find(&board, task);
    if (found == NULL) {
        return;
    }
    if (task != state.task) {
        if (is_working()) { // the timer goes on, for something else
            write_down(now_ms(), pomo_remaining_ms(pomo, now_ms()));
            state.run_left_ms = pomo_remaining_ms(pomo, now_ms());
        }
        state.task = task;
        strlcpy(state.title, found->title, sizeof(state.title));
    }
    if (pomo->phase != POMO_FOCUS) { // whoever starts working has had enough of the break
        pomo->config.auto_focus = false;
        pomo_skip(pomo, now_ms());
    }
    if (pomo->status != POMO_RUNNING) {
        pomo_toggle(pomo, now_ms());
        state.run_left_ms = pomo_remaining_ms(pomo, now_ms());
    }
    changed();
}

void focus_toggle(void)
{
    if (is_working()) {
        write_down(now_ms(), pomo_remaining_ms(pomo, now_ms()));
    }
    pomo_toggle(pomo, now_ms());
    state.run_left_ms = pomo_remaining_ms(pomo, now_ms());
    changed();
}

void focus_stop(void)
{
    if (is_working()) {
        write_down(now_ms(), pomo_remaining_ms(pomo, now_ms()));
    }
    if (pomo->phase == POMO_FOCUS) {
        pomo_reset(pomo);
    } else {
        pomo_skip(pomo, now_ms());
    }
    state.task = 0;
    changed();
}

void focus_set_lengths(int focus, int rest, bool auto_rest)
{
    pomo->config.minutes[POMO_FOCUS] = focus;
    pomo->config.minutes[POMO_SHORT_BREAK] = rest;
    pomo->config.auto_break = auto_rest;
    pomo_config_changed(pomo);
    changed();
}

void focus_tick(void)
{
    bool any = false;
    pomo_status_t status = pomo->status;
    pomo_check(pomo, now_ms()); // the clock may have been set back
    for (;;) {
        pomo_t before = *pomo;
        if (!pomo_tick(pomo, now_ms())) {
            break;
        }
        if (before.phase == POMO_FOCUS) {
            write_down(before.end_ms, 0);
        }
        any = true;
    }
    if (any || pomo->status != status) {
        changed(); // the alarm makes the sound
    }
}

int focus_task(void) { return state.task; }
const char *focus_title(void) { return state.title; }

void focus_load(void)
{
    static const pomo_config_t config = {.minutes = {25, 5, 15}, .cycle = 4, .auto_break = true};
    size_t size;
    void *file = box_file_load(FILE_NAME, &size);
    if (file && size == sizeof(state) && *(int32_t *)file == FORMAT) {
        memcpy(&state, file, sizeof(state));
        pomo_check(pomo, now_ms());
    } else {
        state.format = FORMAT;
        pomo_init(pomo, &config);
    }
    free(file);
    focus_tick(); // what has ended since
    changed();
}
