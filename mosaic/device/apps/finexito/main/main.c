// Finexito on the desk: what to do today, one task at a time, and how long it takes. Tasks are written on the web. The
// screens are in app.json; this fills them in. The tasks are in board.c and sync.c, the timer in focus.c.
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include "board.h"
#include "box.h"
#include "focus.h"
#include "memo.h"
#include "sync.h"

#define SHOWN 40 // tasks in one list

static int task_on_page; // whose page is open, or 0

// ---- What the screens show ----

static const char *const flag_tones[] = {"", "danger", "warning", "info", "neutral"};

// "Work · 25 min"
static void describe(char *text, size_t size, const task_t *task, bool with_project)
{
    char length[24] = "";
    if (task->seconds > 0) {
        board_show_length(length, task->seconds);
    }
    const char *project = with_project ? board_project_name(&board, task->project) : "";
    snprintf(text, size, "%s%s%s", project, project[0] && length[0] ? " · " : "", length);
}

static void put_tasks(box_values_t *values, const char *key, int project)
{
    static task_t *list[BOARD_TASKS];
    int today = box_clock_day(), count = board_list(&board, today, project, list);
    box_values_t *rows = box_put_list(values, key);
    for (int i = 0; i < count && i < SHOWN; i++) {
        char about[128], day[24] = "";
        const task_t *task = list[i];
        describe(about, sizeof(about), task, project == 0);
        // On today's page only what is late needs a day
        if (task->due != NO_DAY && (project || task->due < today)) {
            board_show_day(day, task->due, today);
        }
        box_values_t *row = box_add_item(rows);
        box_put_int(row, "id", task->id);
        box_put_text(row, "title", task->title);
        box_put_text(row, "about", about);
        box_put_text(row, "tone", flag_tones[task->priority]);
        box_put_text(row, "day", day);
        box_put_text(row, "day_tone", task->due < today ? "danger" : task->due == today ? "warning" : "neutral");
        box_put_bool(row, "now", task->id == focus_task());
    }
    box_put_int(values, "more", LV_MAX(count - SHOWN, 0));
}

static void put_projects(box_values_t *values)
{
    box_values_t *rows = box_put_list(values, "projects");
    for (int p = 0; p < board.project_count; p++) {
        int open = 0;
        for (int i = 0; i < board.task_count; i++) {
            open += board.tasks[i].project == board.projects[p].id && !board.tasks[i].done;
        }
        if (open > 0) {
            box_values_t *row = box_add_item(rows);
            box_put_int(row, "id", board.projects[p].id);
            box_put_text(row, "name", board.projects[p].name);
            box_put_int(row, "open", open);
        }
    }
}

static void put_task(box_values_t *values, const task_t *task)
{
    static const char *const priorities[] = {"", "1, urgent", "2", "3", "None"};
    char day[24], spent[64], length[24], labels[160] = "";
    int today = box_clock_day();
    board_show_day(day, task->due, today);
    snprintf(spent, sizeof(spent), "None yet");
    if (task->seconds > 0) {
        board_show_length(length, task->seconds);
        snprintf(spent, sizeof(spent), "%s", length);
        if (board.day == today && task->seconds_today > 0 && task->seconds_today < task->seconds) {
            board_show_length(length, task->seconds_today);
            snprintf(spent + strlen(spent), sizeof(spent) - strlen(spent), ", %s today", length);
        }
    }
    box_values_t *all = box_put_list(values, "labels"), *choices = box_put_list(values, "priorities");
    for (int i = 0; i < board.label_count; i++) {
        bool on = task->labels & 1u << i;
        if (on) {
            strlcat(labels, labels[0] ? ", " : "", sizeof(labels));
            strlcat(labels, board.labels[i].name, sizeof(labels));
        }
        box_values_t *row = box_add_item(all);
        box_put_int(row, "id", board.labels[i].id);
        box_put_text(row, "name", board.labels[i].name);
        box_put_bool(row, "on", on);
    }
    for (int i = 1; i <= 4; i++) {
        box_values_t *row = box_add_item(choices);
        box_put_int(row, "value", i);
        box_put_text(row, "name", priorities[i]);
        box_put_text(row, "tone", flag_tones[i]);
        box_put_bool(row, "on", task->priority == i);
    }
    int waiting = memo_waiting(task->id);
    char memos[48] = "Tap, or hold +";
    if (task->memos + waiting > 0) {
        snprintf(memos, sizeof(memos), waiting ? "%d, %d to be sent" : "%d", task->memos + waiting, waiting);
    }
    box_put_text(values, "memos", memos);
    bool is_mine = task->id == focus_task();
    box_put_int(values, "id", task->id);
    box_put_text(values, "title", task->title);
    box_put_text(values, "project", board_project_name(&board, task->project));
    box_put_bool(values, "done", task->done);
    box_put_text(values, "priority", priorities[task->priority]);
    box_put_text(values, "tone", flag_tones[task->priority]);
    box_put_text(values, "day", day);
    box_put_bool(values, "is_today", task->due != NO_DAY && task->due <= today);
    box_put_text(values, "spent", spent);
    box_put_text(values, "label_names", labels[0] ? labels : "None");
    box_put_bool(values, "in_focus", is_mine && pomo->status != POMO_READY);
}

static void put_focus(box_values_t *values)
{
    static const char *const buttons[] = {[POMO_READY] = "Start", [POMO_RUNNING] = "Pause", [POMO_PAUSED] = "Go on"};
    struct timeval now;
    gettimeofday(&now, NULL);
    int left = (pomo_remaining_ms(pomo, now.tv_sec * 1000LL + now.tv_usec / 1000) + 999) / 1000;
    char time[24];
    snprintf(time, sizeof(time), "%d:%02d", left / 60, left % 60);
    bool rest = pomo->phase != POMO_FOCUS;
    box_put_bool(values, "active", focus_task() != 0);
    box_put_int(values, "id", focus_task());
    box_put_text(values, "title", focus_title());
    box_put_text(values, "time", time);
    box_put_int(values, "left", left);
    box_put_int(values, "total", pomo->total_ms / 1000);
    box_put_text(values, "phase", pomo->status == POMO_PAUSED ? "Paused" : rest ? "Break" : "Focus");
    box_put_text(values, "tone", rest ? "positive" : "danger");
    box_put_text(values, "button", buttons[pomo->status]);
    box_put_int(values, "minutes", pomo->config.minutes[POMO_FOCUS]);
    box_put_int(values, "rest", pomo->config.minutes[POMO_SHORT_BREAK]);
    box_put_bool(values, "auto_rest", pomo->config.auto_break);
}

static void fill(box_values_t *values)
{
    const box_values_t *route = box_get_values(values, "route");
    int id = box_get_int(route, "task", 0), project = box_get_int(route, "project", 0);
    task_on_page = id;

    put_focus(box_put_values(values, "focus"));
    box_put_bool(values, "loading", sync_state() == SYNC_NEVER);
    box_put_bool(values, "no_owner", sync_state() == SYNC_NO_OWNER);
    char waiting[48] = "";
    if (board.queued && sync_state() == SYNC_OFFLINE) {
        snprintf(waiting, sizeof(waiting), board.queued == 1 ? "1 change waits for Wi-Fi" : "%d changes wait for Wi-Fi", board.queued);
    }
    box_put_text(values, "waiting", waiting);
    if (id) {
        const task_t *task = board_find(&board, id);
        box_values_t *shown = box_put_values(values, "task");
        box_put_bool(shown, "there", task != NULL);
        if (task) {
            put_task(shown, task);
        }
    } else if (project) {
        box_put_text(values, "project", board_project_name(&board, project));
        put_tasks(values, "tasks", project);
    } else {
        int seconds = 0;
        for (int i = 0; i < board.task_count; i++) {
            seconds += board.day == box_clock_day() ? board.tasks[i].seconds_today : 0;
        }
        char worked[24] = "";
        if (seconds > 0) {
            board_show_length(worked, seconds);
        }
        box_put_text(values, "worked", worked);
        box_put_text(values, "empty", sync_state() != SYNC_NEVER ? "Nothing for today. Choose something below."
                                      : sync_is_asking()         ? "Fetching your tasks"
                                                                 : "Your tasks could not be fetched yet. Trying again.");
        put_tasks(values, "tasks", 0);
        put_projects(values);
    }
}

// ---- What the user does ----

static int next_monday(int today)
{
    return today + 7 - (today + 3) % 7; // 1970 began on a Thursday
}

static void on_action(const char *name, const box_values_t *params)
{
    int id = box_get_int(params, "id", 0), today = box_clock_day();
    if (strcmp(name, "done") == 0) {
        if (id == focus_task()) {
            focus_stop();
        }
        sync_change((change_t){.kind = CHANGE_DONE, .task = id, .value = 1});
        box_sound_play(BOX_SOUND_UP);
    } else if (strcmp(name, "reopen") == 0) {
        sync_change((change_t){.kind = CHANGE_DONE, .task = id, .value = 0});
    } else if (strcmp(name, "priority") == 0) {
        sync_change((change_t){.kind = CHANGE_PRIORITY, .task = id, .value = LV_CLAMP(1, box_get_int(params, "value", 4), 4)});
        ui_nav_pop();
    } else if (strcmp(name, "label") == 0) {
        sync_change((change_t){.kind = CHANGE_LABEL, .task = id, .label = box_get_int(params, "label", 0),
                               .on = !box_get_bool(params, "on", false)});
    } else if (strcmp(name, "day") == 0) {
        const char *day = box_get_text(params, "day");
        sync_change((change_t){.kind = CHANGE_DUE, .task = id,
                               .value = strcmp(day, "today") == 0      ? today
                                        : strcmp(day, "tomorrow") == 0 ? today + 1
                                        : strcmp(day, "monday") == 0   ? next_monday(today)
                                                                       : NO_DAY});
        ui_nav_pop();
    } else if (strcmp(name, "focus") == 0) {
        focus_on(id);
    } else if (strcmp(name, "toggle") == 0 && focus_task()) {
        focus_toggle();
    } else if (strcmp(name, "stop") == 0) {
        focus_stop();
        ui_nav_pop();
    } else if (strcmp(name, "settings") == 0) {
        focus_set_lengths(LV_CLAMP(5, box_get_int(params, "minutes", 25), 90), LV_CLAMP(1, box_get_int(params, "rest", 5), 30),
                          box_get_bool(params, "auto_rest", true));
    } else if (strcmp(name, "memo") == 0 && board_find(&board, id)) {
        memo_start(id, box_get_bool(params, "held", false));
    } else if (strcmp(name, "sync") == 0) {
        sync_now();
    }
}

// Turning the device goes on with the timer, or starts one for the task whose page is open
static void on_event(box_event_t event)
{
    if (event == BOX_EVENT_ONLINE) {
        sync_now();
    } else if (event == BOX_EVENT_TURNED && pomo->status != POMO_RUNNING) {
        const task_t *task = task_on_page ? board_find(&board, task_on_page) : NULL;
        if (task && !task->done) {
            focus_on(task->id);
        } else if (focus_task()) {
            focus_toggle();
        } else {
            return;
        }
        box_screen_wake();
        box_sound_play(BOX_SOUND_TICK);
    }
}

static void on_tick(lv_timer_t *timer)
{
    static int ticks, shown;
    focus_tick();
    memo_tick();
    if (++ticks % 5 == 0) {
        sync_tick();
    }
    struct timeval now;
    gettimeofday(&now, NULL);
    int left = pomo_remaining_ms(pomo, now.tv_sec * 1000LL + now.tv_usec / 1000) / 1000;
    if (left != shown) {
        shown = left;
        box_screens_refresh();
    }
}

// ---- For testing: ./dev send board "ff 1490" ----

static void on_board(const char *args)
{
    printf("%d tasks, %d changes waiting, sync %d; task %d, timer phase %d, status %d, %d s left\n", board.task_count, board.queued,
           sync_state(), focus_task(), pomo->phase, pomo->status, (int)(pomo->total_ms / 1000));
}

static void on_fast_forward(const char *args) { pomo->end_ms -= atoi(args) * 1000LL; }

void app_main(void)
{
    static const box_screens_t screens = {fill, on_action};
    sync_load();
    focus_load();
    box_screens_open(&screens);
    sync_now();
    box_event_set(on_event);
    lv_timer_create(on_tick, 200, NULL);
    box_console_add("board", on_board);
    box_console_add("ff", on_fast_forward);
}
