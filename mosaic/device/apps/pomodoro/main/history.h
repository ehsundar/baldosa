// Focus time per day for the last week. Saved as it is, so changing these types discards old data.
#pragma once

#include <stdint.h>

#define HISTORY_DAYS 7

typedef struct {
    int32_t day; // days since 1970
    int32_t seconds;
    int32_t sessions;
} history_day_t;

typedef struct {
    history_day_t days[HISTORY_DAYS];
} history_t;

void history_add(history_t *history, int day, int seconds, int sessions);
history_day_t history_get(const history_t *history, int day);
