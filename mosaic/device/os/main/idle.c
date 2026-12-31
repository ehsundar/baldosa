#include "idle.h"

#define SLACK_MS 100 // the question itself wakes the screen, a moment after the call that asked for it

idle_step_t idle_update(idle_t *idle, bool needed, uint32_t unused_ms, uint32_t elapsed_ms)
{
    if (needed) {
        idle->asked = false;
        idle->free_ms = 0;
        return IDLE_WAIT;
    }
    if (!idle->asked) {
        if (idle->free_ms < idle->ask_after_ms) { // no further, or it would start again at 0 after 49 days
            idle->free_ms += elapsed_ms;
        }
        if (unused_ms < idle->ask_after_ms || idle->free_ms < idle->ask_after_ms) {
            return IDLE_WAIT;
        }
        idle->asked = true;
        idle->asked_ago_ms = 0;
        return IDLE_ASK; // the caller wakes the screen, which counts as use, so unused_ms starts again
    }
    idle->asked_ago_ms += elapsed_ms;
    if (unused_ms + SLACK_MS < idle->asked_ago_ms) { // used since the question
        idle->asked = false;
        return IDLE_WAIT;
    }
    return idle->asked_ago_ms >= idle->answer_ms ? IDLE_OFF : IDLE_WAIT;
}
