// Decides when a device that nobody uses asks whether to stay on, and when it switches itself off. Without LVGL and
// ESP-IDF, so that ./dev test os can check it.
#pragma once

#include <stdbool.h>
#include <stdint.h>

typedef enum { IDLE_WAIT, IDLE_ASK, IDLE_OFF } idle_step_t;

typedef struct {
    uint32_t ask_after_ms, answer_ms;
    bool asked;
    uint32_t asked_ago_ms;
    uint32_t free_ms; // since it was last needed
} idle_t;

// Call regularly. `unused_ms`: since the last touch, button or notification. `elapsed_ms`: since the last call. `needed`:
// it has something to do, a cable, or the user wants it always on. After IDLE_ASK, any use counts as an answer.
idle_step_t idle_update(idle_t *idle, bool needed, uint32_t unused_ms, uint32_t elapsed_ms);
