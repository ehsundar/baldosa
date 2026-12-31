#include "notify.h"

#include <string.h>
#include "account.h"
#include "box_system.h"
#include "cJSON.h"
#include "esp_log.h"
#include "net.h"
#include "packages.h"
#include "runtime.h"
#include "sync.h"
#include "tile.h"

#define URL        "/mosaic/api/v1/device/notifications"
#define FIRST_S    6   // after the start, when the first check for apps is through
#define POLL_S     30  // until the server says something else
#define POLL_MAX_S 600 // while the server or the network cannot be reached
#define LINGER_S   20  // longer than a request can take, so that the radio stays on between two
#define WAITING    16  // more stay on the server
#define SHOWN_MS   8000
#define SWIPE      40 // pixels
#define ACTIVE_MS  30000 // whoever touched the device this recently is looking at it

static const char *TAG = "notify";

static cJSON *waiting; // as the server sent them. The first one is on the screen
static cJSON *shown, *opened; // ids the server does not know about yet
static lv_obj_t *card;
static int left_ms;    // until the card goes away
static uint32_t shown_at;
static bool attended;  // is anyone there? If not, it stays until somebody is
static bool asking;
static int next_s = FIRST_S, interval_s = POLL_S;

static const char *text_of(const cJSON *node, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(node, key));
    return text ? text : "";
}

// ---- The card ----

static void show_next(void);

static void on_gone(lv_anim_t *anim)
{
    lv_obj_delete(anim->var);
    show_next();
}

static void set_y(void *object, int32_t y) { lv_obj_set_y(object, y); }

static void slide(int from, int to, lv_anim_completed_cb_t then)
{
    lv_anim_t anim;
    lv_anim_init(&anim);
    lv_anim_set_var(&anim, card);
    lv_anim_set_exec_cb(&anim, set_y);
    lv_anim_set_values(&anim, from, to);
    lv_anim_set_duration(&anim, UI_ANIM_MS);
    lv_anim_set_path_cb(&anim, lv_anim_path_ease_out);
    lv_anim_set_completed_cb(&anim, then);
    lv_anim_start(&anim);
}

static void hide(void)
{
    if (card) {
        // Only now: if the device is switched off before anybody has seen it, the server sends it again
        const char *id = text_of(cJSON_GetArrayItem(waiting, 0), "id");
        if (id[0]) {
            cJSON_AddItemToArray(shown, cJSON_CreateString(id));
        }
        cJSON_DeleteItemFromArray(waiting, 0);
        lv_obj_set_clickable(card, false);
        slide(lv_obj_get_y(card), -lv_obj_get_height(card), on_gone);
        card = NULL;
    }
}

static void on_tap(lv_event_t *event)
{
    if (card == NULL) {
        return;
    }
    const cJSON *notice = cJSON_GetArrayItem(waiting, 0);
    if (text_of(notice, "id")[0]) {
        cJSON_AddItemToArray(opened, cJSON_CreateString(text_of(notice, "id")));
    }
    runtime_open_at(text_of(notice, "app"), text_of(notice, "route"));
    hide();
}

// Up or sideways puts the card away
static void on_drag(lv_event_t *event)
{
    static lv_point_t start;
    lv_indev_t *indev = lv_indev_active();
    lv_point_t point;
    lv_indev_get_point(indev, &point);
    if (lv_event_get_code(event) == LV_EVENT_PRESSED) {
        start = point;
    } else if (start.y - point.y > SWIPE || LV_ABS(point.x - start.x) > SWIPE) {
        lv_indev_wait_release(indev); // lifting the finger is not a tap
        hide();
    }
}

static lv_obj_t *add_label(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *text, int lines)
{
    lv_obj_t *label = ui_text(parent, font, color, text);
    lv_obj_set_width(label, lv_pct(100));
    lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_DOTS);
    lv_obj_set_style_max_height(label, lines * lv_font_get_line_height(font), 0);
    return label;
}

static void show_next(void)
{
    const cJSON *notice = cJSON_GetArrayItem(waiting, 0);
    if (card || notice == NULL) {
        return;
    }
    card = ui_box(lv_layer_sys());
    lv_obj_move_to_index(card, 0); // below what covers a dark screen, so that waking it presses nothing
    lv_obj_set_width(card, 480 - 2 * UI_CORNER);
    lv_obj_align(card, LV_ALIGN_TOP_MID, 0, 0);
    lv_obj_set_flex_flow(card, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(card, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_all(card, UI_MARGIN, 0);
    lv_obj_set_style_pad_column(card, UI_GAP, 0);
    lv_obj_set_style_radius(card, 44, 0);
    lv_obj_set_style_bg_color(card, UI_SURFACE_2, 0);
    lv_obj_set_style_bg_color(card, UI_SURFACE_3, LV_STATE_PRESSED);
    lv_obj_set_style_bg_opa(card, LV_OPA_COVER, 0);
    lv_obj_set_clickable(card, true);
    lv_obj_add_event_cb(card, on_tap, LV_EVENT_CLICKED, NULL);
    lv_obj_add_event_cb(card, on_drag, LV_EVENT_PRESSED, NULL);
    lv_obj_add_event_cb(card, on_drag, LV_EVENT_PRESSING, NULL);

    const char *app = text_of(notice, "app"), *text = text_of(notice, "text");
    const uint16_t *icon = packages_icon(app);
    if (icon) {
        lv_obj_set_clickable(tile_create(card, 72, icon), false);
    }
    lv_obj_t *texts = ui_box(card);
    lv_obj_set_flex_grow(texts, 1);
    lv_obj_set_flex_flow(texts, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(texts, 2, 0);
    add_label(texts, &ui_font_headline, UI_TEXT, text_of(notice, "title"), 2);
    if (text[0]) {
        add_label(texts, &ui_font_caption, UI_TEXT_2, text, 4);
    }
    lv_obj_update_layout(card);
    slide(-lv_obj_get_height(card), UI_CORNER, NULL);

    attended = box_screen_idle_ms() < ACTIVE_MS;
    left_ms = SHOWN_MS;
    shown_at = lv_tick_get();
    box_screen_wake();
    const char *sound = text_of(notice, "sound");
    if (strcmp(sound, "none") != 0) {
        box_sound_play(strcmp(sound, "up") == 0     ? BOX_SOUND_UP
                       : strcmp(sound, "down") == 0 ? BOX_SOUND_DOWN
                       : strcmp(sound, "tick") == 0 ? BOX_SOUND_TICK
                                                    : BOX_SOUND_NOTICE);
    }
}

void notify_show(const char *app, const char *route, const char *title, const char *text, const char *sound)
{
    if (cJSON_GetArraySize(waiting) >= WAITING) {
        return;
    }
    cJSON *notice = cJSON_CreateObject();
    cJSON_AddStringToObject(notice, "app", app);
    cJSON_AddStringToObject(notice, "route", route);
    cJSON_AddStringToObject(notice, "title", title);
    cJSON_AddStringToObject(notice, "text", text);
    cJSON_AddStringToObject(notice, "sound", sound);
    cJSON_AddItemToArray(waiting, notice);
    show_next();
}

// ---- The server ----

static bool contains(const cJSON *ids, const char *id)
{
    const cJSON *item;
    cJSON_ArrayForEach(item, ids) {
        const char *other = cJSON_IsString(item) ? item->valuestring : text_of(item, "id");
        if (strcmp(other, id) == 0) {
            return true;
        }
    }
    return false;
}

static void remove_first(cJSON *list, int count)
{
    while (count-- > 0) {
        cJSON_DeleteItemFromArray(list, 0);
    }
}

// The server repeats what it has not been told about
static void take(const cJSON *notices)
{
    cJSON *notice;
    cJSON_ArrayForEach(notice, notices) {
        const char *id = text_of(notice, "id");
        if (id[0] && !contains(waiting, id) && !contains(shown, id) && cJSON_GetArraySize(waiting) < WAITING) {
            ESP_LOGI(TAG, "%s for %s", id, text_of(notice, "app"));
            cJSON_AddItemToArray(waiting, cJSON_Duplicate(notice, true));
        }
    }
    show_next();
}

static int seconds_of(const cJSON *json, const char *key)
{
    const cJSON *item = cJSON_GetObjectItemCaseSensitive(json, key);
    return cJSON_IsNumber(item) ? LV_CLAMP(5, item->valueint, 24 * 3600) : POLL_S;
}

static void ask_job(void *unused)
{
    cJSON *json = NULL;
    net_answer_t answer = {0};
    if (net_join() == NULL) {
        cJSON *report = cJSON_CreateObject();
        box_lock();
        int shown_count = cJSON_GetArraySize(shown), opened_count = cJSON_GetArraySize(opened);
        cJSON_AddItemToObject(report, "shown", cJSON_Duplicate(shown, true));
        cJSON_AddItemToObject(report, "opened", cJSON_Duplicate(opened, true));
        box_unlock();
        char *body = cJSON_PrintUnformatted(report);
        cJSON_Delete(report);
        answer = net_request(&(net_request_t){.method = "POST", .url = URL, .body = body, .as_device = true});
        cJSON_free(body);
        if (answer.status == 401) { // it does not know this device yet, or not any more
            account_register();
        }
        json = answer.status == 200 && answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
        box_lock();
        if (json) {
            remove_first(shown, shown_count);
            remove_first(opened, opened_count);
            take(cJSON_GetObjectItemCaseSensitive(json, "notifications"));
            sync_notice(text_of(json, "apps"));
        }
        box_unlock();
        free(answer.data);
    }
    box_lock();
    bool powered = box_power_is_external();
    interval_s = json ? seconds_of(json, powered ? "poll_secs" : "battery_poll_secs") : LV_MIN(interval_s * 2, POLL_MAX_S);
    // Joining a network takes longer and more power than staying in it for half a minute. On the battery the
    // radio is off in between.
    net_set_linger(json && powered ? interval_s + LINGER_S : 0);
    next_s = interval_s;
    asking = false;
    box_unlock();
    cJSON_Delete(json);
}

void notify_check(void) { next_s = 1; }

static void on_second(lv_timer_t *timer)
{
    if (card) {
        attended = attended || box_screen_idle_ms() + 100 < lv_tick_elaps(shown_at); // showing it woke the screen
        left_ms -= attended ? 1000 : 0;
        if (left_ms <= 0) {
            hide();
        }
    }
    if (!asking && --next_s <= 0) {
        char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE];
        if (box_wifi_names(names) == 0) {
            next_s = POLL_S;
            return;
        }
        asking = net_start(ask_job, NULL);
    }
}

void notify_init(void)
{
    waiting = cJSON_CreateArray();
    shown = cJSON_CreateArray();
    opened = cJSON_CreateArray();
    lv_timer_create(on_second, 1000, NULL);
}
