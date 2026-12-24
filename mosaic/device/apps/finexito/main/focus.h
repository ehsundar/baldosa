// Working on a task: a Pomodoro timer that knows what it is for, and writes down the time.
#pragma once

#include "board.h"
#include "pomodoro.h"

extern pomo_t *const pomo; // to look at

void focus_load(void);
int focus_task(void);           // 0 if there is none
const char *focus_title(void);  // also if the task is gone
void focus_on(int task);        // start, or go on with another task without losing the time so far
void focus_toggle(void);        // pause and go on
void focus_stop(void);
void focus_set_lengths(int focus, int rest, bool auto_rest);
void focus_tick(void);          // a few times a second
