#include "sync.h"

#include <stdlib.h>
#include <string.h>

#define BOARD_FILE "board.json"
#define QUEUE_FILE "changes.bin"
#define API        "/todos/api/v1/device/"
#define EVERY_S    60 // while somebody may be looking
#define RETRY_S    10 // while there are no tasks at all
#define SOON_S     2  // after a change, so that several go together
#define AT_ONCE    50 // changes in one request

typedef struct {
    int32_t format, count;
    change_t changes[BOARD_QUEUE];
} saved_queue_t;

board_t board;
static sync_state_t state = SYNC_NEVER;
static bool asking;
static int wait_s;

// ---- Reading the server's answer ----

// strlcpy() may cut a character of several bytes in the middle
static void copy_text(char *to, const char *from, size_t size)
{
    if (strlcpy(to, from, size) < size) {
        return;
    }
    size_t end = size - 1;
    while (end > 0 && (from[end] & 0xC0) == 0x80) {
        end--;
    }
    to[end] = '\0';
}

static int read_names(named_t *names, int max, const box_values_t *list)
{
    int count = 0;
    for (const box_values_t *item = box_get_first(list); item && count < max; item = box_get_next(item)) {
        names[count].id = box_get_int(item, "id", 0);
        copy_text(names[count++].name, box_get_text(item, "name"), sizeof(names[0].name));
    }
    return count;
}

static void read_task(task_t *task, const box_values_t *item)
{
    *task = (task_t){
        .id = box_get_int(item, "id", 0),
        .project = box_get_int(item, "project", 0),
        .priority = LV_CLAMP(1, box_get_int(item, "priority", 4), 4),
        .due = board_read_day(box_get_text(item, "due")),
        .seconds = box_get_int(item, "seconds", 0),
        .seconds_today = box_get_int(item, "seconds_today", 0),
        .memos = box_get_int(item, "memos", 0),
    };
    copy_text(task->title, box_get_text(item, "title"), sizeof(task->title));
    const box_values_t *label = box_get_first(box_get_values(item, "labels"));
    for (; label; label = box_get_next(label)) {
        for (int i = 0; i < board.label_count; i++) {
            task->labels |= board.labels[i].id == box_get_int(label, NULL, 0) ? 1u << i : 0;
        }
    }
}

static bool read_board(const box_values_t *answer)
{
    const box_values_t *tasks = box_get_values(answer, "tasks");
    if (tasks == NULL) {
        return false;
    }
    // What was just ticked off here is gone at the server, but may still be on the screen
    static task_t kept[8];
    int keep = 0;
    for (int i = 0; i < board.task_count && keep < 8; i++) {
        if (board.tasks[i].done) {
            kept[keep++] = board.tasks[i];
        }
    }
    board.day = board_read_day(box_get_text(answer, "day"));
    board.project_count = read_names(board.projects, BOARD_PROJECTS, box_get_values(answer, "projects"));
    board.label_count = read_names(board.labels, BOARD_LABELS, box_get_values(answer, "labels"));
    board.task_count = 0;
    for (const box_values_t *item = box_get_first(tasks); item && board.task_count < BOARD_TASKS; item = box_get_next(item)) {
        read_task(&board.tasks[board.task_count++], item);
    }
    for (int i = 0; i < keep && board.task_count < BOARD_TASKS; i++) {
        if (board_find(&board, kept[i].id) == NULL) {
            board.tasks[board.task_count++] = kept[i];
        }
    }
    return true;
}

// ---- Files ----

static void save_queue(void)
{
    static saved_queue_t file;
    file.format = sizeof(change_t);
    file.count = board.queued;
    memcpy(file.changes, board.queue, board.queued * sizeof(change_t));
    box_file_save(QUEUE_FILE, &file, offsetof(saved_queue_t, changes) + board.queued * sizeof(change_t));
}

void sync_load(void)
{
    char *text = box_file_load(BOARD_FILE, NULL);
    box_values_t *answer = text ? box_values_read(text) : NULL;
    if (answer && read_board(answer)) {
        state = SYNC_FINE;
    }
    box_values_free(answer);
    free(text);
    size_t size;
    saved_queue_t *file = box_file_load(QUEUE_FILE, &size);
    if (file && size >= offsetof(saved_queue_t, changes) && file->format == sizeof(change_t) && file->count <= BOARD_QUEUE
        && size == offsetof(saved_queue_t, changes) + file->count * sizeof(change_t)) {
        memcpy(board.queue, file->changes, file->count * sizeof(change_t));
        board.queued = file->count;
        board_synced(&board);
    }
    free(file);
}

// ---- Asking ----

static void put_change(box_values_t *item, const change_t *change)
{
    static const char *const kinds[] = {"done", "priority", "label", "due", "focus"};
    char day[24];
    box_put_text(item, "type", kinds[change->kind]);
    box_put_int(item, "task", change->task);
    switch (change->kind) {
    case CHANGE_DONE: box_put_bool(item, "done", change->value); break;
    case CHANGE_PRIORITY: box_put_int(item, "priority", change->value); break;
    case CHANGE_LABEL:
        box_put_int(item, "label", change->label);
        box_put_bool(item, "on", change->on);
        break;
    case CHANGE_DUE:
        board_write_day(day, change->value);
        box_put_text(item, "due", change->value == NO_DAY ? "" : day);
        break;
    case CHANGE_FOCUS:
        board_write_day(day, change->day);
        box_put_text(item, "id", change->id);
        box_put_int(item, "started_at", change->started);
        box_put_int(item, "seconds", change->value);
        box_put_text(item, "day", day);
        break;
    }
}

static void on_answer(int status, const box_values_t *answer, void *unused)
{
    asking = false;
    wait_s = EVERY_S;
    if (status == 200 && read_board(answer)) {
        state = SYNC_FINE;
        char *text = box_values_write(answer);
        if (text) {
            box_file_save(BOARD_FILE, text, strlen(text));
        }
        free(text);
        bool sent = board.sending > 0;
        board_synced(&board);
        if (sent) {
            save_queue();
        }
        wait_s = board.queued ? SOON_S : EVERY_S;
    } else if (status == 400 && board.sending > 0) {
        // The server will never take these, and what comes after them should not wait for ever
        printf("the server refused %d changes\n", board.sending);
        board_synced(&board);
        save_queue();
        state = SYNC_REFUSED;
        wait_s = SOON_S;
    } else {
        board.sending = 0;
        state = status == 409 ? SYNC_NO_OWNER : state == SYNC_NEVER || state == SYNC_NO_OWNER ? SYNC_NEVER : SYNC_OFFLINE;
        wait_s = state == SYNC_NEVER ? RETRY_S : EVERY_S;
    }
    box_screens_refresh();
}

void sync_now(void)
{
    if (asking) {
        return;
    }
    char day[24], path[80];
    board_write_day(day, box_clock_day());
    if (board.queued == 0) {
        snprintf(path, sizeof(path), API "board?day=%s", day);
        asking = box_server_ask(path, NULL, on_answer, NULL);
        return;
    }
    box_values_t *body = box_values_new(), *list = box_put_list(body, "changes");
    box_put_text(body, "day", day);
    board.sending = LV_MIN(board.queued, AT_ONCE);
    for (int i = 0; i < board.sending; i++) {
        put_change(box_add_item(list), &board.queue[i]);
    }
    asking = box_server_ask(API "changes", body, on_answer, NULL);
    board.sending = asking ? board.sending : 0;
}

void sync_change(change_t change)
{
    if (!board_change(&board, &change)) {
        ui_alert("Too much is waiting", "Connect to Wi-Fi first. This change was not kept.");
        return;
    }
    save_queue();
    wait_s = LV_MIN(wait_s, SOON_S);
    box_screens_refresh();
}

void sync_tick(void)
{
    if (--wait_s <= 0 && !asking && (box_screen_is_on() || board.queued)) {
        wait_s = EVERY_S;
        sync_now();
    }
}

sync_state_t sync_state(void) { return state; }
bool sync_is_asking(void) { return asking; }
