#include "board.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

task_t *board_find(board_t *board, int id)
{
    for (int i = 0; i < board->task_count; i++) {
        if (board->tasks[i].id == id) {
            return &board->tasks[i];
        }
    }
    return NULL;
}

const char *board_project_name(const board_t *board, int id)
{
    for (int i = 0; i < board->project_count; i++) {
        if (board->projects[i].id == id) {
            return board->projects[i].name;
        }
    }
    return "";
}

bool board_is_for(const board_t *board, const task_t *task, int day)
{
    return (task->due != NO_DAY && task->due <= day) || (board->day == day && task->seconds_today > 0);
}

static int by_urgency(const void *a, const void *b)
{
    const task_t *one = *(task_t *const *)a, *other = *(task_t *const *)b;
    if (one->priority != other->priority) {
        return one->priority - other->priority;
    }
    if (one->due != other->due) {
        return one->due == NO_DAY ? 1 : other->due == NO_DAY ? -1 : one->due - other->due;
    }
    return one < other ? -1 : 1; // the server's order
}

int board_list(board_t *board, int day, int project, task_t *list[BOARD_TASKS])
{
    int count = 0;
    for (int i = 0; i < board->task_count; i++) {
        task_t *task = &board->tasks[i];
        if (!task->done && (project ? task->project == project : board_is_for(board, task, day))) {
            list[count++] = task;
        }
    }
    qsort(list, count, sizeof(list[0]), by_urgency);
    return count;
}

// ---- Changes ----

static void apply(board_t *board, const change_t *change)
{
    task_t *task = board_find(board, change->task);
    if (task == NULL) {
        return;
    }
    switch (change->kind) {
    case CHANGE_DONE: task->done = change->value; break;
    case CHANGE_PRIORITY: task->priority = change->value; break;
    case CHANGE_DUE: task->due = change->value; break;
    case CHANGE_LABEL:
        for (int i = 0; i < board->label_count; i++) {
            if (board->labels[i].id == change->label) {
                task->labels = change->on ? task->labels | 1u << i : task->labels & ~(1u << i);
            }
        }
        break;
    case CHANGE_FOCUS:
        task->seconds += change->value;
        task->seconds_today += change->day == board->day ? change->value : 0;
        break;
    }
}

// All but focus set something, so a later change of the same thing replaces the earlier one
static bool replaces(const change_t *next, const change_t *earlier)
{
    return next->kind != CHANGE_FOCUS && next->kind == earlier->kind && next->task == earlier->task
           && (next->kind != CHANGE_LABEL || next->label == earlier->label);
}

bool board_change(board_t *board, const change_t *change)
{
    int place = board->queued;
    for (int i = board->sending; i < board->queued; i++) {
        if (replaces(change, &board->queue[i])) {
            place = i;
        }
    }
    if (place == BOARD_QUEUE) {
        return false;
    }
    if (place < board->queued) { // to the end, because the order between different things counts
        memmove(&board->queue[place], &board->queue[place + 1], (board->queued - place - 1) * sizeof(change_t));
        board->queued--;
    }
    board->queue[board->queued++] = *change;
    apply(board, change);
    return true;
}

void board_synced(board_t *board)
{
    board->queued -= board->sending;
    memmove(board->queue, board->queue + board->sending, board->queued * sizeof(change_t));
    board->sending = 0;
    for (int i = 0; i < board->queued; i++) {
        apply(board, &board->queue[i]);
    }
}

// ---- Days, after Howard Hinnant's algorithms ----

static void to_date(int days, int *year, int *month, int *day)
{
    days += 719468;
    int era = (days >= 0 ? days : days - 146096) / 146097, of_era = days - era * 146097;
    int years = (of_era - of_era / 1460 + of_era / 36524 - of_era / 146096) / 365;
    int of_year = of_era - (365 * years + years / 4 - years / 100), m = (5 * of_year + 2) / 153;
    *day = of_year - (153 * m + 2) / 5 + 1;
    *month = m < 10 ? m + 3 : m - 9;
    *year = years + era * 400 + (*month <= 2);
}

static int from_date(int year, int month, int day)
{
    year -= month <= 2;
    int era = (year >= 0 ? year : year - 399) / 400, of_era = year - era * 400;
    int of_year = (153 * (month + (month > 2 ? -3 : 9)) + 2) / 5 + day - 1;
    return era * 146097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719468;
}

void board_write_day(char text[24], int day)
{
    int year, month, date;
    to_date(day, &year, &month, &date);
    snprintf(text, 24, "%04d-%02d-%02d", year % 10000, month % 100, date % 100);
}

int board_read_day(const char *text)
{
    int year, month, day;
    if (sscanf(text, "%4d-%2d-%2d", &year, &month, &day) != 3 || month < 1 || month > 12 || day < 1 || day > 31) {
        return NO_DAY;
    }
    return from_date(year, month, day);
}

void board_show_day(char text[24], int day, int today)
{
    static const char *const weekdays[] = {"Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"};
    static const char *const months[] = {"Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"};
    int away = day - today;
    if (day == NO_DAY) {
        snprintf(text, 24, "No day");
    } else if (away >= -1 && away <= 1) {
        snprintf(text, 24, "%s", away < 0 ? "Yesterday" : away ? "Tomorrow" : "Today");
    } else if (away > 1 && away < 7) {
        snprintf(text, 24, "%s", weekdays[day % 7]); // 1970 began on a Thursday
    } else {
        int year, month, date;
        to_date(day, &year, &month, &date);
        snprintf(text, 24, "%d %s", date, months[month - 1]);
    }
}

void board_show_length(char text[24], int seconds)
{
    int minutes = seconds < 60 ? 1 : seconds / 60;
    if (minutes < 60) {
        snprintf(text, 24, "%d min", minutes);
    } else if (minutes % 60 == 0) {
        snprintf(text, 24, "%d h", minutes / 60);
    } else {
        snprintf(text, 24, "%d h %d min", minutes / 60, minutes % 60);
    }
}
