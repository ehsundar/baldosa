#include "memo.h"

#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include "box.h"
#include "esp_random.h"
#include "sync.h"

// Everything about a memo is in the name of its file: m/<id>_<task>_<when, UTC>_<seconds>.wav
#define FOLDER   "m"
#define NAME     64
#define MAX_S    60
#define RETRY_MS 60000

typedef struct {
    char name[NAME], id[33];
    int task, seconds;
    long long when;
} memo_t;

static lv_obj_t *sign, *time_label; // on the screen while it records
static int task_of;
static bool held;
static char sending[NAME]; // or empty
static uint32_t tried_at;
static bool refused; // until the app is opened again
static int counted_task = -1, counted; // looking through the files every second would be a waste

// ---- Recording ----

static bool read_name(const char *name, memo_t *memo)
{
    strlcpy(memo->name, name, sizeof(memo->name));
    return sscanf(name, "%32[0-9a-f]_%d_%lld_%d.wav", memo->id, &memo->task, &memo->when, &memo->seconds) == 4;
}

static void finish(void)
{
    lv_obj_delete_async(sign);
    sign = NULL;
    size_t size;
    void *file = box_record_stop(&size);
    if (file == NULL) {
        return; // hardly more than a click
    }
    struct timeval now;
    gettimeofday(&now, NULL);
    int seconds = LV_MAX(size / 11025, 1);
    long long utc = box_clock_utc() ? box_clock_utc() : now.tv_sec;
    char name[128];
    snprintf(name, sizeof(name), FOLDER "/%08x%08x%08x%08x_%d_%lld_%d.wav", (unsigned)esp_random(), (unsigned)esp_random(),
             (unsigned)esp_random(), (unsigned)esp_random(), task_of, utc - seconds, seconds);
    if (box_file_save(name, file, size)) {
        box_sound_play(BOX_SOUND_TICK);
        tried_at = 0;
    } else {
        ui_alert("Not kept", "There is not enough storage for this memo.");
    }
    free(file);
    counted_task = -1;
    box_screens_refresh();
}

static void on_tap(lv_event_t *event)
{
    if (sign) {
        finish();
    }
}

void memo_start(int task, bool by_button)
{
    if (sign || !box_record_start(MAX_S)) {
        return;
    }
    task_of = task;
    held = by_button;
    // Over everything, so that it cannot be missed that the device listens
    sign = ui_box(lv_layer_top());
    lv_obj_set_size(sign, lv_pct(100), lv_pct(100));
    lv_obj_set_style_bg_color(sign, UI_BACKGROUND, 0);
    lv_obj_set_style_bg_opa(sign, LV_OPA_COVER, 0);
    lv_obj_set_clickable(sign, true);
    lv_obj_add_event_cb(sign, on_tap, LV_EVENT_CLICKED, NULL);
    lv_obj_t *dot = ui_box(sign);
    lv_obj_set_size(dot, 28, 28);
    lv_obj_set_style_radius(dot, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(dot, UI_RED, 0);
    lv_obj_set_style_bg_opa(dot, LV_OPA_COVER, 0);
    lv_obj_align(dot, LV_ALIGN_CENTER, 0, -120);
    lv_obj_align(ui_text(sign, &ui_font_headline, UI_RED, "Recording"), LV_ALIGN_CENTER, 0, -70);
    time_label = ui_text(sign, &ui_font_number, UI_TEXT, "0:00");
    lv_obj_align(time_label, LV_ALIGN_CENTER, 0, 0);
    lv_obj_align(ui_text(sign, &ui_font_caption, UI_TEXT_2, held ? "Let go of + to keep it" : "Tap to keep it"),
                 LV_ALIGN_CENTER, 0, 80);
}

// ---- Sending ----

typedef struct {
    int task, count; // of the task, or of all with 0
    memo_t first;
} search_t;

static void on_file(const char *name, size_t size, void *user_data)
{
    search_t *search = user_data;
    memo_t memo;
    if (read_name(name, &memo) && (search->task == 0 || search->task == memo.task)) {
        search->first = search->count++ ? search->first : memo;
    }
}

static search_t find(int task)
{
    search_t search = {.task = task};
    box_file_list(FOLDER, on_file, &search);
    return search;
}

int memo_waiting(int task)
{
    if (task != counted_task) {
        counted_task = task;
        counted = find(task).count;
    }
    return counted;
}

static void on_answer(int status, const box_values_t *answer, void *unused)
{
    char name[NAME + 4];
    snprintf(name, sizeof(name), FOLDER "/%s", sending);
    sending[0] = '\0';
    if (status == 204) {
        box_file_delete(name);
        counted_task = -1;
        tried_at = 0; // the next one
        sync_now();   // shows it on the task
    } else if (status >= 400 && status < 500 && status != 401 && status != 409) {
        refused = true;
        ui_alert("Memo not sent", "The server did not take it. It is still on this device.");
    }
}

static void send_next(void)
{
    search_t search = find(0);
    tried_at = LV_MAX(lv_tick_get(), 1);
    if (search.count == 0) {
        return;
    }
    const memo_t *memo = &search.first;
    char name[NAME + 4], path[160], day[24];
    snprintf(name, sizeof(name), FOLDER "/%s", memo->name);
    size_t size;
    void *file = box_file_load(name, &size);
    if (file == NULL) {
        return;
    }
    struct timeval now;
    gettimeofday(&now, NULL);
    long long ahead = box_clock_utc() ? now.tv_sec - box_clock_utc() : 0; // of UTC
    board_write_day(day, (memo->when + ahead) / (24 * 3600));
    snprintf(path, sizeof(path), "/todos/api/v1/device/memos/%s?task=%d&recorded_at=%lld&seconds=%d&day=%s", memo->id,
             memo->task, memo->when, memo->seconds, day);
    if (box_server_send(path, file, size, "audio/wav", on_answer, NULL)) {
        strlcpy(sending, memo->name, sizeof(sending));
    }
}

void memo_tick(void)
{
    if (sign) {
        int ms = box_record_ms();
        lv_label_set_text_fmt(time_label, "%d:%02d", ms / 60000, ms / 1000 % 60);
        box_screen_wake();
        if (ms >= MAX_S * 1000 - 100 || (held && !box_key_is_down(BOX_KEY_PLUS))) {
            finish();
        }
    } else if (!sending[0] && !refused && (tried_at == 0 || lv_tick_elaps(tried_at) > RETRY_MS)) {
        send_next();
    }
}
