#include "listen.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "account.h"
#include "box_system.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "net.h"
#include "pieces.h"
#include "runtime.h"
#include "wifi.h"

#define ROOM_MOST  120 // pieces of a second that wait for the server: 2.6 MB
#define ROOM_LEAST 20
#define SPARE      (1024 * 1024) // memory left for everything else
#define CHECK_MS   100
#define LEVEL_MS   50
#define RETRY_MS   5000
#define BUSY_MS    (30 * 60 * 1000) // after this, what could not be sent is not worth the battery
#define LINES      40 // on the screen
#define TRIES      3  // for a piece that the server cannot understand
#define PATH       "/scribe/api/v1/device/sound/"
#define DOT        16

static const char *TAG = "listen";

static pieces_t pieces; // protected by `mutex`, because the microphone has a task of its own
static SemaphoreHandle_t mutex;
static uint8_t *memory;
static piece_t *list;
static uint8_t *sending; // one piece, for the job

// Protected by the LVGL lock
static bool on, job_waits;
static bool recording; // the server keeps the sound of this session
static uint32_t retry_at; // tick, or 0
static uint32_t stopped_at; // tick
static char owner[ACCOUNT_OWNER_SIZE]; // whose words these are
static char session[37];
static char problem[128];
static cJSON *lines, *words; // [{text, at}], and what may still change
static cJSON *level;

// Only for the job
static int64_t ahead;       // of the time since the start: UTC in milliseconds
static bool ahead_is_known; // for this session. It never changes in one, because pieces belong together by their times
static int failed, refused; // in a row
static uint32_t stuck_at;   // the piece at which the server last lost its memory
static int stuck;           // how often in a row, though the ones before it went well again
static lv_obj_t *dot;

// Pieces have the time since the start, which nobody sets while they wait
static int64_t now_ms(void) { return esp_timer_get_time() / 1000; }

static void lock(void) { xSemaphoreTake(mutex, portMAX_DELAY); }
static void unlock(void) { xSemaphoreGive(mutex); }

// In the microphone's task
static void hear(const uint8_t *sound, float decibels)
{
    lock();
    if (memory) {
        pieces_add(&pieces, sound, decibels, now_ms());
    }
    unlock();
}

static void set_problem(const char *text)
{
    if (strcmp(problem, text) != 0) {
        strlcpy(problem, text, sizeof(problem));
        runtime_refresh();
    }
}

static const char *text_of(const cJSON *json, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, key));
    return text ? text : "";
}

// ---- With the server ----

static void take_words(const cJSON *answer)
{
    const cJSON *line;
    cJSON_ArrayForEach(line, cJSON_GetObjectItemCaseSensitive(answer, "lines")) {
        cJSON *copy = cJSON_CreateObject();
        cJSON_AddStringToObject(copy, "text", text_of(line, "text"));
        cJSON_AddStringToObject(copy, "at", text_of(line, "at"));
        cJSON_AddItemToArray(lines, copy);
        if (cJSON_GetArraySize(lines) > LINES) {
            cJSON_DeleteItemFromArray(lines, 0);
        }
    }
    cJSON_Delete(words);
    words = cJSON_CreateString(text_of(answer, "open"));
}

static void let_go(void)
{
    lock();
    heap_caps_free(memory);
    memory = NULL;
    unlock();
}

// What was said near one person is nobody else's to read, and what waits must not go to another account
static void follow_owner(void)
{
    if (strcmp(owner, account_owner()) == 0) {
        return;
    }
    strlcpy(owner, account_owner(), sizeof(owner));
    listen_stop();
    let_go();
    cJSON_Delete(lines);
    cJSON_Delete(words);
    lines = cJSON_CreateArray();
    words = cJSON_CreateString("");
    set_problem("");
}

static void send_job(void *unused)
{
    piece_t piece;
    char path[200], day[12];
    char asked_by[ACCOUNT_OWNER_SIZE];
    box_lock();
    follow_owner();
    strlcpy(asked_by, owner, sizeof(asked_by));
    box_unlock();
    lock();
    bool any = memory && pieces_next(&pieces, &piece, sending);
    if (any && stuck >= TRIES && piece.seq == stuck_at) { // it is this one that the server cannot live with
        ESP_LOGW(TAG, "piece %" PRIu32 " is left out", piece.seq);
        pieces_skip(&pieces, piece.seq);
        stuck = 0;
        any = pieces_next(&pieces, &piece, sending);
    }
    unlock();
    net_answer_t answer = {0};
    const char *no_network = any ? net_join() : NULL;
    const char *token = any && !no_network ? account_token() : NULL;
    if (token) {
        box_lock();
        struct tm today = box_clock_now();
        if (!ahead_is_known) {
            int64_t utc = box_clock_utc(); // 0 if it is not known: the server notices, and counts from its own time
            ahead = utc ? utc * 1000 - now_ms() : 0;
            ahead_is_known = true;
        }
        strftime(day, sizeof(day), "%Y-%m-%d", &today);
        snprintf(path, sizeof(path), PATH "%s?seq=%" PRIu32 "&at=%" PRId64 "&day=%s%s%s%s", session, piece.seq, piece.at + ahead, day,
                 piece.fresh ? "&fresh=true" : "", piece.end ? "&end=true" : "", recording ? "&record=true" : "");
        box_unlock();
        answer = net_request(&(net_request_t){.method = "POST", .url = path, .body = (const char *)sending,
                                              .body_size = piece.size, .type = "audio/basic", .token = token});
    }
    cJSON *json = answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    const cJSON *kept = cJSON_GetObjectItemCaseSensitive(json, "kept");
    failed = answer.status == 422 ? failed + 1 : 0;
    if (answer.status == 412) {
        stuck = piece.seq == stuck_at ? stuck + 1 : 1;
        stuck_at = piece.seq;
    } else if (answer.status == 200 && piece.seq >= stuck_at) {
        stuck = 0;
    }
    refused = answer.status == 401 ? refused + 1 : 0;
    if (refused) {
        account_drop_token(); // the next one tells whether this device still has an owner
    }
    lock();
    if (memory && answer.status == 200 && cJSON_IsNumber(kept)) {
        pieces_done(&pieces, piece.seq, kept->valuedouble);
    } else if (memory && answer.status == 412) {
        pieces_restart(&pieces);
    } else if (memory && failed >= TRIES) {
        ESP_LOGW(TAG, "piece %" PRIu32 " is left out", piece.seq);
        pieces_skip(&pieces, piece.seq);
        failed = 0;
    }
    unlock();

    box_lock();
    job_waits = false;
    retry_at = answer.status == 412 && stuck > 1 ? LV_MAX(lv_tick_get(), 1) : 0;
    follow_owner();
    if (answer.status == 200 && strcmp(asked_by, owner) == 0) {
        take_words(json);
        bool no_room = cJSON_IsTrue(cJSON_GetObjectItemCaseSensitive(json, "no_room"));
        set_problem(no_room ? "The server has no room for the sound. The words are still written down." : "");
    } else if (any && answer.status != 200 && answer.status != 412 && refused != 1) {
        retry_at = LV_MAX(lv_tick_get(), 1);
        const char *message = text_of(cJSON_GetObjectItemCaseSensitive(json, "error"), "message");
        if (answer.status == 403 || (!token && !no_network && !account_owner()[0])) { // trying again would not help
            ESP_LOGW(TAG, "not allowed");
            listen_stop();
            let_go();
            message = answer.status == 403 ? "You do not have Scribe yet. Ask whoever runs it." : "This device is not paired.";
        }
        message = refused ? "This device is signed out. It tries again." : message;
        set_problem(message[0] ? message : "No connection. What is said is kept for a while.");
    }
    box_unlock();
    cJSON_Delete(json);
    free(answer.data);
}

// Everything is there, and nothing more comes: the session is over. If this does not get through, the server notices by
// itself after a while.
static void end_job(void *unused)
{
    char path[100], asked_by[ACCOUNT_OWNER_SIZE];
    box_lock();
    follow_owner();
    strlcpy(asked_by, owner, sizeof(asked_by));
    bool due = memory && !on;
    snprintf(path, sizeof(path), PATH "%s/end", session);
    box_unlock();
    net_answer_t answer = {0};
    const char *token = due && !net_join() ? account_token() : NULL;
    if (token) {
        answer = net_request(&(net_request_t){.method = "POST", .url = path, .token = token});
    }
    if (answer.status == 401) {
        account_drop_token();
    }
    box_lock();
    job_waits = false;
    retry_at = on ? 0 : LV_MAX(lv_tick_get(), 1);
    follow_owner();
    // A server that does not know this, or refuses it, would not change its mind
    bool settled = answer.status >= 200 && answer.status < 500 && answer.status != 401 && answer.status != 429;
    lock();
    bool more = memory && !pieces_all_sent(&pieces); // somebody started and stopped again meanwhile
    unlock();
    if (settled && !on && !more && strcmp(asked_by, owner) == 0) { // else it goes on
        let_go();
    }
    box_unlock();
    free(answer.data);
}

static void on_level(lv_timer_t *timer)
{
    if (on) {
        lock();
        int now = memory ? pieces.level : 0;
        unlock();
        cJSON_SetNumberValue(level, now);
    }
}

static void on_check(lv_timer_t *timer)
{
    follow_owner();
    lv_obj_set_hidden(dot, !on);
    lv_obj_set_width(dot, recording ? 2 * DOT : DOT);
    if (memory == NULL || job_waits) {
        return;
    }
    lock();
    bool all_sent = pieces_all_sent(&pieces);
    bool any = pieces.last_seq > 0;
    unlock();
    bool may_try = retry_at == 0 || lv_tick_elaps(retry_at) > RETRY_MS;
    if (all_sent && !on && (!any || lv_tick_elaps(stopped_at) > BUSY_MS)) {
        let_go(); // the server never heard of it, or will notice by itself
    } else if (all_sent && !on && may_try) {
        job_waits = net_start(end_job, NULL);
    } else if (!all_sent && may_try) {
        job_waits = net_start(send_job, NULL);
    }
}

// ---- On and off ----

static void name_session(void)
{
    uint8_t b[16];
    esp_fill_random(b, sizeof(b));
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    snprintf(session, sizeof(session), "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x", b[0], b[1], b[2], b[3],
             b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]);
}

const char *listen_start(bool record)
{
    if (on) {
        return record == recording ? NULL : "It is listening already. Stop it first.";
    }
    if (!account_owner()[0]) {
        return "Pair this device first.";
    }
    if (!wifi_is_set_up()) {
        return "Connect to Wi-Fi first.";
    }
    if (memory && record != recording) {
        return "The last session is still on its way to the server. It needs a connection for that.";
    }
    if (memory == NULL) { // else the last one is still being sent, and goes on
        size_t largest = heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM);
        int room = largest > SPARE ? LV_MIN((largest - SPARE) / PIECES_SIZE - 1, ROOM_MOST) : 0;
        uint8_t *sound = room >= ROOM_LEAST ? heap_caps_malloc((size_t)(room + 1) * PIECES_SIZE, MALLOC_CAP_SPIRAM) : NULL;
        if (sound == NULL) {
            return "There is not enough memory. Restart the device.";
        }
        name_session();
        recording = record;
        ahead_is_known = false;
        stuck = 0;
        stuck_at = 0;
        lock();
        pieces_init(&pieces, sound, list, room);
        memory = sound;
        unlock();
        ESP_LOGI(TAG, "room for %d s", room);
    }
    on = true;
    retry_at = 0;
    set_problem("");
    box_screen_stay_dim(true);
    box_microphone_hear(hear);
    runtime_refresh();
    return NULL;
}

void listen_stop(void)
{
    if (!on) {
        return;
    }
    on = false;
    stopped_at = lv_tick_get();
    cJSON_SetNumberValue(level, 0);
    box_microphone_hear(NULL);
    box_screen_stay_dim(false);
    lock();
    if (memory) {
        pieces_end(&pieces);
    }
    unlock();
    runtime_refresh();
}

bool listen_is_on(void) { return on; }
bool listen_is_busy(void) { return on || (memory && lv_tick_elaps(stopped_at) < BUSY_MS); }

// ---- What apps see ----

const cJSON *listen_live(const char *name)
{
    return strcmp(name, "level") == 0 ? level : strcmp(name, "lines") == 0 ? lines : strcmp(name, "open") == 0 ? words : NULL;
}

cJSON *listen_describe(void)
{
    cJSON *listen = cJSON_CreateObject();
    cJSON_AddBoolToObject(listen, "on", on);
    cJSON_AddBoolToObject(listen, "recording", on && recording);
    cJSON_AddStringToObject(listen, "problem", problem);
    cJSON_AddItemToObject(listen, "level", cJSON_Duplicate(level, false));
    cJSON_AddItemToObject(listen, "open", cJSON_Duplicate(words, false));
    cJSON_AddItemToObject(listen, "lines", cJSON_Duplicate(lines, true));
    return listen;
}

void listen_print(void)
{
    lock();
    printf("listening %s%s, %d pieces wait (%d sent, room for %d), last %" PRIu32 "%s, quiet is %.1f dB. %s\n", on ? "on" : "off", on && recording ? " with sound" : "",
           memory ? pieces.count : 0, memory ? pieces.sent : 0, memory ? pieces.room : 0, memory ? pieces.last_seq : 0,
           memory && pieces.lost ? ", some were lost" : "", memory ? pieces.floor : 0.0f, problem);
    unlock();
}

static void on_command(const char *what)
{
    bool record = strcmp(what, "record") == 0;
    const char *refused = record || strcmp(what, "on") == 0 ? listen_start(record) : NULL;
    if (strcmp(what, "off") == 0) {
        listen_stop();
    }
    if (refused) {
        printf("%s\n", refused);
    }
    listen_print();
}

void listen_init(void)
{
    mutex = xSemaphoreCreateMutex();
    list = heap_caps_calloc(ROOM_MOST + 1, sizeof(*list), MALLOC_CAP_SPIRAM);
    sending = heap_caps_malloc(PIECES_SIZE, MALLOC_CAP_SPIRAM);
    assert(mutex && list && sending);
    strlcpy(owner, account_owner(), sizeof(owner));
    level = cJSON_CreateNumber(0);
    lines = cJSON_CreateArray();
    words = cJSON_CreateString("");

    // Over everything, in the middle of the top edge, where no title is
    dot = ui_box(lv_layer_sys());
    lv_obj_set_size(dot, DOT, DOT);
    lv_obj_set_style_radius(dot, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(dot, UI_RED, 0);
    lv_obj_set_style_bg_opa(dot, LV_OPA_COVER, 0);
    lv_obj_align(dot, LV_ALIGN_TOP_MID, 0, UI_GAP_S);
    lv_obj_set_hidden(dot, true);

    box_console_add("listen", on_command);
    lv_timer_create(on_check, CHECK_MS, NULL);
    lv_timer_create(on_level, LEVEL_MS, NULL);
}
