#include "pomodoro.h"

static void enter(pomo_t *pomo, pomo_phase_t phase)
{
    pomo->phase = phase;
    pomo->status = POMO_READY;
    pomo->total_ms = pomo->config.minutes[phase] * 60000LL;
    pomo->remaining_ms = pomo->total_ms;
}

static void advance(pomo_t *pomo, bool finished, int64_t now_ms)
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
    if (pomo->phase == POMO_FOCUS ? pomo->config.auto_focus : pomo->config.auto_break) {
        pomo_toggle(pomo, now_ms);
    }
}

void pomo_init(pomo_t *pomo, const pomo_config_t *config)
{
    *pomo = (pomo_t){.config = *config};
    enter(pomo, POMO_FOCUS);
}

pomo_saved_t pomo_save(const pomo_t *pomo, int64_t now_ms)
{
    return (pomo_saved_t){pomo->phase, pomo->completed, pomo->total_ms, pomo_remaining_ms(pomo, now_ms)};
}

void pomo_restore(pomo_t *pomo, const pomo_saved_t *saved)
{
    if (saved->phase < POMO_FOCUS || saved->phase > POMO_LONG_BREAK || saved->completed < 0
        || saved->remaining_ms < 0 || saved->remaining_ms > saved->total_ms) {
        return;
    }
    pomo->completed = saved->completed;
    enter(pomo, saved->phase);
    if (saved->remaining_ms < saved->total_ms) { // it had begun, so it keeps its length
        pomo->total_ms = saved->total_ms;
        pomo->remaining_ms = saved->remaining_ms;
        pomo->status = POMO_PAUSED;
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
    advance(pomo, false, now_ms);
}

bool pomo_tick(pomo_t *pomo, int64_t now_ms)
{
    if (pomo->status != POMO_RUNNING || now_ms < pomo->end_ms) {
        return false;
    }
    advance(pomo, true, now_ms);
    return true;
}
