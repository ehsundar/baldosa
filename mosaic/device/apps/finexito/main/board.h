// The tasks on the device, and what was done to them that the server does not know yet. Plain C, tested by test/test.c.
//
// Every change is applied here at once and waits in a queue. The server answers with its own tasks, and what is still
// waiting is applied to those again, so nothing jumps back while there is no network.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define BOARD_TASKS    200
#define BOARD_PROJECTS 100
#define BOARD_LABELS   30 // as many as fit into task_t.labels
#define BOARD_QUEUE    100
#define NO_DAY         INT32_MIN

typedef struct {
    int id;
    char title[200];
    int project;
    int priority;    // 1-4
    int due;         // days since 1970, or NO_DAY
    uint32_t labels; // one bit for each of board_t.labels
    int seconds, seconds_today;
    int memos;       // that the server has
    bool done;       // here, just now
} task_t;

typedef struct {
    int id;
    char name[64];
} named_t;

typedef enum { CHANGE_DONE, CHANGE_PRIORITY, CHANGE_LABEL, CHANGE_DUE, CHANGE_FOCUS } change_kind_t;

typedef struct {
    change_kind_t kind;
    int task;
    int value;       // done 0 or 1, priority, day, or seconds of focus
    int label;       // its id
    bool on;
    int day;         // for focus: when it was
    int64_t started; // UTC
    char id[37];     // so that the server counts it once
} change_t;

typedef struct {
    int day; // that seconds_today is about
    task_t tasks[BOARD_TASKS];
    named_t projects[BOARD_PROJECTS], labels[BOARD_LABELS];
    int task_count, project_count, label_count;
    change_t queue[BOARD_QUEUE];
    int queued;
    int sending; // so many of the first ones are on their way to the server, and stay as they are
} board_t;

task_t *board_find(board_t *board, int id);
const char *board_project_name(const board_t *board, int id);

// Due by `day`, or worked on that day
bool board_is_for(const board_t *board, const task_t *task, int day);

// The open tasks for `day`, or with `project` those of a project: the most urgent first. Returns how many.
int board_list(board_t *board, int day, int project, task_t *list[BOARD_TASKS]);

// Apply a change and queue it. False if the queue is full.
bool board_change(board_t *board, const change_t *change);

// The server has what was `sending`, and its tasks are in the board now: apply the others to them.
void board_synced(board_t *board);

// "2026-12-24" and days since 1970
void board_write_day(char text[24], int day);
int board_read_day(const char *text); // NO_DAY if it is not one

// "Today", "Tomorrow", "Yesterday", "Friday" within a week, "31 Dec"
void board_show_day(char text[24], int day, int today);

// "1 h 5 min"
void board_show_length(char text[24], int seconds);
