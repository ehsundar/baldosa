#include "history.h"

// Every day has a fixed slot, so a new day overwrites the one from a week earlier.
history_day_t history_get(const history_t *history, int day)
{
    history_day_t found = history->days[day % HISTORY_DAYS];
    return found.day == day ? found : (history_day_t){.day = day};
}

void history_add(history_t *history, int day, int seconds, int sessions)
{
    history_day_t updated = history_get(history, day);
    updated.seconds += seconds;
    updated.sessions += sessions;
    history->days[day % HISTORY_DAYS] = updated;
}
