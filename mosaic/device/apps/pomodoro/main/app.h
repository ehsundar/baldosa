#pragma once

#include "history.h"
#include "pomodoro.h"

#define FOCUS_COLOR       UI_RED
#define SHORT_BREAK_COLOR UI_GREEN
#define LONG_BREAK_COLOR  UI_BLUE

extern pomo_t pomo;
extern history_t history;

// Save the settings, apply them and redraw.
void app_config_changed(void);
void app_restart_cycle(void);

void settings_page_open(void);
void stats_page_open(void);
