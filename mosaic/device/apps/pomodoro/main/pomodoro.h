// The Pomodoro rules, without any display or hardware code. Tested by test/test.c.
// Time is passed in as milliseconds of local time since 1970, so that a timer goes on while the app is closed.
#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef enum { POMO_FOCUS, POMO_SHORT_BREAK, POMO_LONG_BREAK } pomo_phase_t;
typedef enum { POMO_READY, POMO_RUNNING, POMO_PAUSED } pomo_status_t;

typedef struct {
    int minutes[3];  // by phase
    int cycle;       // focus sessions before a long break
    bool auto_break; // start breaks without a tap
    bool auto_focus;
} pomo_config_t;

typedef struct {
    pomo_config_t config; // may be changed at any time, see pomo_config_changed()
    pomo_phase_t phase;
    pomo_status_t status;
    int completed;        // focus sessions finished in this cycle
    int64_t total_ms;     // length of the current phase
    int64_t remaining_ms; // when not running
    int64_t end_ms;       // when running
} pomo_t;

void pomo_init(pomo_t *pomo, const pomo_config_t *config);

// After loading a saved one: puts right what cannot be, because the clock was set or the data is damaged.
void pomo_check(pomo_t *pomo, int64_t now_ms);

// Apply new lengths. A phase that has already begun keeps its old one.
void pomo_config_changed(pomo_t *pomo);

int64_t pomo_remaining_ms(const pomo_t *pomo, int64_t now_ms);

// Start, pause or resume.
void pomo_toggle(pomo_t *pomo, int64_t now_ms);

// Back to the beginning of the current phase.
void pomo_reset(pomo_t *pomo);

// Back to the first focus session.
void pomo_restart_cycle(pomo_t *pomo);

// Move on to the next phase. A skipped focus session does not count towards the cycle.
void pomo_skip(pomo_t *pomo, int64_t now_ms);

// Call regularly, until it returns false: after a while without calls, several phases may have ended. True if one has;
// `pomo` is then already in the next one, which began when this one ended.
bool pomo_tick(pomo_t *pomo, int64_t now_ms);
