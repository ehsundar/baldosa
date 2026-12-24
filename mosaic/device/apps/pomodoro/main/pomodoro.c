#include "pomodoro.h"

#define SMALL_MS     60000LL // the clock was only corrected a little
#define FORGOTTEN_MS (12 * 3600 * 1000LL) // nobody is there any more, so it does not go on by itself

static void enter(pomo_t *pomo, pomo_phase_t phase)
{
    pomo->phase = phase;
    pomo->status = POMO_READY;
    pomo->total_ms = pomo->config.minutes[phase] * 60000LL;
    pomo->remaining_ms = pomo->total_ms;
}

// `at_ms` is when the phase ended
static void advance(pomo_t *pomo, bool finished, bool go_on, int64_t at_ms)
{
    if (pomo->phase == POMO_FOCUS) {
        pomo->completed += finished;
        enter(pomo, pomo->completed >= pomo->config.cycle ? POMO_LONG_BREAK : POMO_SHORT_BREAK);
    } else {
        if (pomo->phase == POMO_LONG_BREAK) {
            pomo->completed = 0;
        }
        enter(pomo, POMO_FOCUS);
    }
    if (go_on && (pomo->phase == POMO_FOCUS ? pomo->config.auto_focus : pomo->config.auto_break)) {
        pomo_toggle(pomo, at_ms);
    }
}

void pomo_init(pomo_t *pomo, const pomo_config_t *config)
{
    *pomo = (pomo_t){.config = *config};
    enter(pomo, POMO_FOCUS);
}

void pomo_check(pomo_t *pomo, int64_t now_ms)
{
    if (pomo->phase > POMO_LONG_BREAK || pomo->status > POMO_PAUSED || pomo->completed < 0 || pomo->total_ms <= 0
        || pomo->remaining_ms < 0 || pomo->remaining_ms > pomo->total_ms) {
        pomo_restart_cycle(pomo);
    } else if (pomo->status == POMO_RUNNING && pomo->end_ms - now_ms > pomo->remaining_ms + SMALL_MS) {
        pomo->status = POMO_PAUSED; // the clock went back. `remaining_ms` is from when it was started last
    }
}

void pomo_config_changed(pomo_t *pomo)
{
    if (pomo->status == POMO_READY) {
        enter(pomo, pomo->phase);
    }
}

int64_t pomo_remaining_ms(const pomo_t *pomo, int64_t now_ms)
{
    if (pomo->status != POMO_RUNNING) {
        return pomo->remaining_ms;
    }
    return pomo->end_ms > now_ms ? pomo->end_ms - now_ms : 0;
}

void pomo_toggle(pomo_t *pomo, int64_t now_ms)
{
    if (pomo->status == POMO_RUNNING) {
        pomo->remaining_ms = pomo_remaining_ms(pomo, now_ms);
        pomo->status = POMO_PAUSED;
    } else {
        pomo->end_ms = now_ms + pomo->remaining_ms;
        pomo->status = POMO_RUNNING;
    }
}

void pomo_reset(pomo_t *pomo)
{
    enter(pomo, pomo->phase);
}

void pomo_restart_cycle(pomo_t *pomo)
{
    pomo->completed = 0;
    enter(pomo, POMO_FOCUS);
}

void pomo_skip(pomo_t *pomo, int64_t now_ms)
{
    advance(pomo, false, true, now_ms);
}

bool pomo_tick(pomo_t *pomo, int64_t now_ms)
{
    if (pomo->status != POMO_RUNNING || now_ms < pomo->end_ms) {
        return false;
    }
    advance(pomo, true, now_ms - pomo->end_ms < FORGOTTEN_MS, pomo->end_ms);
    return true;
}
