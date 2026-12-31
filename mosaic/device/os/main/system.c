#include "system.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "account.h"
#include "apps.h"
#include "box_system.h"
#include "esp_app_desc.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "listen.h"
#include "loader.h"
#include "notify.h"
#include "packages.h"
#include "sync.h"
#include "timekeeper.h"
#include "update.h"
#include "wifi.h"

#define SAVED_MAX   4096 // bytes of JSON per app
#define TIMER_MAX_S (24 * 60 * 60)
#define TIMERS      8
#define ALARMS      24
#define ALARMS_PER_APP 8
#define ALARM_EARLY_US 200000
#define HISTORY     "$history" // in what an app saves. Placeholders cannot name it
#define DAYS        7
#define BATTERY_MS  10000 // reading it uses the bus that the touch screen needs

static const char *TAG = "system";

// ---- Permissions ----

static bool may(const app_t *app, const char *permission)
{
    static const char *const for_system[] = {"settings", "wifi", "apps", "pairing"};
    for (int i = 0; i < sizeof(for_system) / sizeof(for_system[0]); i++) {
        if (strcmp(permission, for_system[i]) == 0 && !app->system) {
            return false;
        }
    }
    if (app->code) { // a native module is trusted with everything but the device itself
        return true;
    }
    const cJSON *item;
    cJSON_ArrayForEach(item, cJSON_GetObjectItemCaseSensitive(app->package, "permissions")) {
        if (cJSON_IsString(item) && strcmp(item->valuestring, permission) == 0) {
            return true;
        }
    }
    return false;
}

// ---- Parameters ----

static const char *text_of(const cJSON *params, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(params, key));
    return text ? text : "";
}

static int to_number(const cJSON *item, int otherwise)
{
    if (cJSON_IsString(item)) { // a part of a route, such as /start/10
        char *end;
        long number = strtol(item->valuestring, &end, 10);
        return end > item->valuestring && *end == '\0' ? number : otherwise;
    }
    return cJSON_IsNumber(item) ? item->valueint : otherwise;
}

static int number_of(const cJSON *params, const char *key, int otherwise)
{
    return to_number(cJSON_GetObjectItemCaseSensitive(params, key), otherwise);
}

// ---- Timers: one for each app. They go on when the app is closed ----

typedef struct {
    char app[16];    // empty if this place is free
    int64_t end_us;  // while it runs
    int64_t left_us; // while it is paused
    int total;       // seconds
    bool paused;
    char label[40];
    char done[32]; // the app's own action that runs at the end, or empty
} countdown_t;

static countdown_t timers[TIMERS];

static countdown_t *find_timer(const char *app)
{
    for (int i = 0; i < TIMERS; i++) {
        if (strcmp(timers[i].app, app) == 0) {
            return &timers[i];
        }
    }
    return NULL;
}

// Of native modules
typedef struct {
    char app[16]; // empty if this place is free
    int64_t at_us;
    char title[40], text[80];
    box_sound_t sound;
} alarm_t;

static alarm_t alarms[ALARMS];

static void ring_alarms(void);
static void clear_alarms(const char *app);

static void on_second(lv_timer_t *timer)
{
    ring_alarms();
    for (int i = 0; i < TIMERS; i++) {
        if (timers[i].app[0] && !timers[i].paused && esp_timer_get_time() >= timers[i].end_us) {
            countdown_t ended = timers[i];
            timers[i] = (countdown_t){0}; // its action may start the next one
            if (ended.done[0]) {
                runtime_run(ended.app, ended.done);
            }
            notify_show(ended.app, "/", ended.label[0] ? ended.label : "Timer", "Time is up.", "down");
            runtime_refresh();
        }
    }
}

static const char *start_timer(app_t *app, const cJSON *params)
{
    int64_t seconds = 60LL * number_of(params, "minutes", 0) + number_of(params, "seconds", 0);
    if (seconds < 1 || seconds > TIMER_MAX_S) {
        return "A timer can run for a second to a day.";
    }
    countdown_t *timer = find_timer(app->id);
    timer = timer ? timer : find_timer("");
    if (timer == NULL) {
        return "Too many timers are running.";
    }
    *timer = (countdown_t){.end_us = esp_timer_get_time() + seconds * 1000000, .total = seconds};
    strlcpy(timer->app, app->id, sizeof(timer->app));
    strlcpy(timer->label, text_of(params, "label"), sizeof(timer->label));
    strlcpy(timer->done, text_of(params, "done"), sizeof(timer->done));
    return NULL;
}

static const char *toggle_timer(app_t *app, const cJSON *params)
{
    countdown_t *timer = find_timer(app->id);
    if (timer && timer->paused) {
        timer->end_us = esp_timer_get_time() + timer->left_us;
        timer->paused = false;
    } else if (timer) {
        timer->left_us = LV_MAX(timer->end_us - esp_timer_get_time(), 1);
        timer->paused = true;
    }
    return NULL;
}

void system_stop_timer(const char *id)
{
    countdown_t *timer = find_timer(id);
    if (timer) {
        *timer = (countdown_t){0};
    }
    clear_alarms(id);
}

bool system_has_timer(void)
{
    for (int i = 0; i < TIMERS; i++) {
        if (timers[i].app[0]) {
            return true;
        }
    }
    for (int i = 0; i < ALARMS; i++) {
        if (alarms[i].app[0]) {
            return true;
        }
    }
    return false;
}

// ---- Alarms of native modules ----

static void ring_alarms(void)
{
    static const char *const sounds[] = {
        [BOX_SOUND_TICK] = "tick", [BOX_SOUND_UP] = "up", [BOX_SOUND_DOWN] = "down", [BOX_SOUND_NOTICE] = "notice"};
    for (int i = 0; i < ALARMS; i++) {
        // The app may think that it is time a little earlier than this timer does
        if (alarms[i].app[0] && esp_timer_get_time() + ALARM_EARLY_US >= alarms[i].at_us) {
            alarm_t due = alarms[i];
            alarms[i] = (alarm_t){0};
            notify_show(due.app, "/", due.title, due.text, sounds[due.sound]);
        }
    }
}

static void clear_alarms(const char *app)
{
    for (int i = 0; i < ALARMS; i++) {
        if (strcmp(alarms[i].app, app) == 0) {
            alarms[i] = (alarm_t){0};
        }
    }
}

void box_alarm_clear(void)
{
    ring_alarms();
    if (loader_running()) {
        clear_alarms(loader_running());
    }
}

void box_alarm_add(int64_t in_ms, const char *title, const char *text, box_sound_t sound)
{
    const char *app = loader_running();
    int mine = 0, place = -1;
    for (int i = 0; app && i < ALARMS; i++) {
        mine += strcmp(alarms[i].app, app) == 0;
        place = alarms[i].app[0] ? place : i;
    }
    if (place < 0 || mine >= ALARMS_PER_APP) {
        ESP_LOGW(TAG, "too many alarms");
        return;
    }
    alarm_t *alarm = &alarms[place];
    *alarm = (alarm_t){.at_us = esp_timer_get_time() + in_ms * 1000, .sound = sound};
    strlcpy(alarm->app, app, sizeof(alarm->app));
    strlcpy(alarm->title, title, sizeof(alarm->title));
    strlcpy(alarm->text, text, sizeof(alarm->text));
}

static const char *stop_timer(app_t *app, const cJSON *params)
{
    system_stop_timer(app->id);
    return NULL;
}

// ---- What an app saves ----

static void get_path(char path[48], const char *id)
{
    snprintf(path, 48, SYSTEM_DATA_FOLDER "/%s.json", id);
}

cJSON *system_load(const char *id)
{
    char path[48];
    get_path(path, id);
    cJSON *data = NULL;
    FILE *file = fopen(path, "rb");
    char *text = file ? heap_caps_malloc(SAVED_MAX, MALLOC_CAP_SPIRAM) : NULL;
    if (text) {
        data = cJSON_ParseWithLength(text, fread(text, 1, SAVED_MAX, file));
    }
    free(text);
    if (file) {
        fclose(file);
    }
    if (!cJSON_IsObject(data)) {
        cJSON_Delete(data);
        data = cJSON_CreateObject();
    }
    return data;
}

void system_forget(const char *id)
{
    char path[48];
    get_path(path, id);
    unlink(path);
}

// Keeps `changed` if it could be saved
static const char *save(app_t *app, cJSON *changed)
{
    char path[48], temporary[56];
    get_path(path, app->id);
    snprintf(temporary, sizeof(temporary), "%s.new", path);
    char *text = cJSON_PrintUnformatted(changed);
    size_t size = text ? strlen(text) : 0;
    const char *problem = NULL;
    if (size == 0 || size > SAVED_MAX) {
        problem = "The app wants to save too much.";
    } else {
        FILE *file = fopen(temporary, "wb");
        bool written = file && fwrite(text, 1, size, file) == size;
        written = file && fclose(file) == 0 && written;
        problem = written && rename(temporary, path) == 0 ? NULL : "Not enough storage.";
    }
    cJSON_free(text);
    if (problem) {
        cJSON_Delete(changed);
    } else {
        cJSON_Delete(app->data);
        app->data = changed;
    }
    return problem;
}

static void put(cJSON *object, const char *key, cJSON *value)
{
    cJSON_DeleteItemFromObjectCaseSensitive(object, key);
    cJSON_AddItemToObject(object, key, value);
}

static const char *set_data(app_t *app, const cJSON *params)
{
    cJSON *changed = cJSON_Duplicate(app->data, true);
    const cJSON *item;
    cJSON_ArrayForEach(item, params) {
        if (item->string[0] != '$') {
            put(changed, item->string, cJSON_Duplicate(item, true));
        }
    }
    return save(app, changed);
}

// What the app has saved, or what its package starts with
static const cJSON *saved(const app_t *app, const char *key)
{
    const cJSON *value = cJSON_GetObjectItemCaseSensitive(app->data, key);
    return value ? value : cJSON_GetObjectItemCaseSensitive(cJSON_GetObjectItemCaseSensitive(app->package, "data"), key);
}

static const char *add_data(app_t *app, const cJSON *params)
{
    const char *key = text_of(params, "key");
    if (!key[0]) {
        return "Nothing to add to.";
    }
    const cJSON *present = saved(app, key);
    long long value = (cJSON_IsNumber(present) ? present->valuedouble : 0) + number_of(params, "by", 1);
    int wrap = number_of(params, "wrap", 0);
    if (wrap > 0) {
        value = (value % wrap + wrap) % wrap;
    }
    cJSON *changed = cJSON_Duplicate(app->data, true);
    put(changed, key, cJSON_CreateNumber(value));
    return save(app, changed);
}

static const char *toggle_data(app_t *app, const cJSON *params)
{
    const char *key = text_of(params, "key");
    if (!key[0]) {
        return "Nothing to change.";
    }
    bool on = cJSON_IsTrue(saved(app, key));
    cJSON *changed = cJSON_Duplicate(app->data, true);
    put(changed, key, cJSON_CreateBool(!on));
    return save(app, changed);
}

// Counts per day, for the last week: {"minutes": {"20810": 25}}
static const char *add_history(app_t *app, const cJSON *params)
{
    const char *key = text_of(params, "key");
    if (!key[0] || !box_clock_is_set()) { // without a date there is no day to count for
        return NULL;
    }
    char day[12];
    int today = box_clock_day();
    snprintf(day, sizeof(day), "%d", today);
    cJSON *changed = cJSON_Duplicate(app->data, true);
    cJSON *history = cJSON_GetObjectItemCaseSensitive(changed, HISTORY);
    history = history ? history : cJSON_AddObjectToObject(changed, HISTORY);
    cJSON *days = cJSON_GetObjectItemCaseSensitive(history, key);
    days = days ? days : cJSON_AddObjectToObject(history, key);
    for (cJSON *item = days->child, *next; item; item = next) {
        next = item->next;
        if (atoi(item->string) <= today - DAYS || atoi(item->string) > today) {
            cJSON_Delete(cJSON_DetachItemViaPointer(days, item));
        }
    }
    const cJSON *present = cJSON_GetObjectItemCaseSensitive(days, day);
    double value = cJSON_IsNumber(present) ? present->valuedouble : 0;
    put(days, day, cJSON_CreateNumber(value + number_of(params, "by", 1)));
    return save(app, changed);
}

static const char *clear_data(app_t *app, const cJSON *params)
{
    return save(app, cJSON_CreateObject());
}

// ---- Other actions ----

static void go_home(void *unused) { runtime_go_home(); }

static const char *close_app(app_t *app, const cJSON *params)
{
    box_app_close(); // later, because the button that was pressed is on a page that this deletes
    return NULL;
}

static const char *play_sound(app_t *app, const cJSON *params)
{
    const char *sound = text_of(params, "sound");
    box_sound_play(strcmp(sound, "up") == 0       ? BOX_SOUND_UP
                   : strcmp(sound, "down") == 0   ? BOX_SOUND_DOWN
                   : strcmp(sound, "notice") == 0 ? BOX_SOUND_NOTICE
                                                  : BOX_SOUND_TICK);
    return NULL;
}

void box_app_close(void) { lv_async_call(go_home, NULL); }
const char *box_owner(void) { return account_owner(); }

static const char *play_notes(app_t *app, const cJSON *params)
{
    box_sound_notes(text_of(params, "notes"), number_of(params, "ms", 150));
    return NULL;
}

// Both only for the app that is being looked at
static const char *wake_screen(app_t *app, const cJSON *params)
{
    if (runtime_is_in_front(app)) {
        box_screen_wake();
    }
    return NULL;
}

static const char *switch_screen_off(app_t *app, const cJSON *params)
{
    if (runtime_is_in_front(app)) {
        box_screen_sleep();
    }
    return NULL;
}

static const char *keep_screen_on(app_t *app, const cJSON *params)
{
    if (runtime_is_in_front(app)) { // not from the end of a timer behind another app
        box_screen_keep_on(cJSON_IsTrue(cJSON_GetObjectItemCaseSensitive(params, "on")));
    }
    return NULL;
}

// Only what is different: a form sends all of its values
static const char *set_settings(app_t *app, const cJSON *params)
{
    int volume = number_of(params, "volume", box_sound_volume());
    if (volume != box_sound_volume()) {
        box_sound_set_volume(LV_CLAMP(0, volume, 100));
        box_sound_play(BOX_SOUND_UP);
    }
    int brightness = number_of(params, "brightness", box_screen_brightness());
    if (brightness != box_screen_brightness()) {
        box_screen_set_brightness(LV_CLAMP(10, brightness, 100), true);
    }
    const cJSON *always_on = cJSON_GetObjectItemCaseSensitive(params, "always_on");
    if (cJSON_IsBool(always_on) && cJSON_IsTrue(always_on) != box_screen_always_on()) {
        box_screen_set_always_on(cJSON_IsTrue(always_on));
    }
    const cJSON *auto_time = cJSON_GetObjectItemCaseSensitive(params, "auto_time");
    if (cJSON_IsBool(auto_time) && cJSON_IsTrue(auto_time) != timekeeper_is_on()) {
        timekeeper_set_on(cJSON_IsTrue(auto_time));
    }
    const cJSON *auto_turn = cJSON_GetObjectItemCaseSensitive(params, "auto_turn");
    if (cJSON_IsBool(auto_turn) && cJSON_IsTrue(auto_turn) != box_screen_auto_turn()) {
        box_screen_set_auto_turn(cJSON_IsTrue(auto_turn));
    }
    return NULL;
}

static const char *restart_update(app_t *app, const cJSON *params) { update_restart(); return NULL; }

static const char *edit_clock(app_t *app, const cJSON *params)
{
    if (strcmp(text_of(params, "part"), "zone") == 0) {
        timekeeper_choose();
    } else if (strcmp(text_of(params, "part"), "date") == 0) {
        box_clock_edit_date();
    } else {
        box_clock_edit_time();
    }
    return NULL;
}

static const char *remove_wifi(app_t *app, const cJSON *params)
{
    return box_wifi_remove(text_of(params, "name")) ? NULL : "This network is not saved.";
}

static const char *open_network(app_t *app, const cJSON *params) { runtime_open_at("settings", "/wifi"); return NULL; }
static const char *scan_wifi(app_t *app, const cJSON *params) { wifi_scan(); return NULL; }
static const char *join_wifi(app_t *app, const cJSON *params) { return wifi_join(text_of(params, "name")); }

static const char *open_app(app_t *app, const cJSON *params)
{
    runtime_open_at(text_of(params, "id"), text_of(params, "route"));
    return NULL;
}

static const char *install_app(app_t *app, const cJSON *params)
{
    if (!manifest_id_is_valid(text_of(params, "id"))) {
        return "There is no such app.";
    }
    sync_install(text_of(params, "id"));
    return NULL;
}

static const char *remove_app(app_t *app, const cJSON *params)
{
    const char *id = text_of(params, "id");
    const package_t *package = packages_find(id);
    if (package == NULL && apps_find(id)) {
        bool from_store = apps_find(id)->from_store;
        apps_remove(id);
        if (from_store) {
            sync_removed(id);
        }
    } else if (package && package->system) {
        return "This app belongs to the system.";
    } else if (package) {
        bool from_store = packages_is_from_store(id);
        packages_remove(id);
        if (from_store) {
            sync_removed(id);
        }
    }
    return NULL;
}

static const char *start_listening(app_t *app, const cJSON *params)
{
    return listen_start(cJSON_IsTrue(cJSON_GetObjectItemCaseSensitive(params, "record")));
}

static const char *stop_listening(app_t *app, const cJSON *params) { listen_stop(); return NULL; }
static const char *toggle_listening(app_t *app, const cJSON *params)
{
    return listen_is_on() ? stop_listening(app, params) : start_listening(app, params);
}

static const char *sync_apps(app_t *app, const cJSON *params) { sync_start(true); return NULL; }
static const char *refresh_account(app_t *app, const cJSON *params) { account_refresh(); return NULL; }
static const char *enter_code(app_t *app, const cJSON *params) { account_enter_code(); return NULL; }
static const char *release_account(app_t *app, const cJSON *params) { account_release(); return NULL; }

const char *system_call(app_t *app, const char *id, const cJSON *params)
{
    static const struct {
        const char *id, *permission; // NULL: every app
        const char *(*run)(app_t *app, const cJSON *params);
    } calls[] = {
        {"system.app.close", NULL, close_app},
        {"system.network.open", NULL, open_network},
        {"system.sound.play", "sound", play_sound},
        {"system.sound.notes", "sound", play_notes},
        {"system.screen.keep_on", "screen", keep_screen_on},
        {"system.screen.wake", "screen", wake_screen},
        {"system.screen.off", "screen", switch_screen_off},
        {"system.timer.start", "timer", start_timer},
        {"system.timer.toggle", "timer", toggle_timer},
        {"system.timer.stop", "timer", stop_timer},
        {"system.listen.start", "listen", start_listening},
        {"system.listen.stop", "listen", stop_listening},
        {"system.listen.toggle", "listen", toggle_listening},
        {"system.data.set", "storage", set_data},
        {"system.data.add", "storage", add_data},
        {"system.data.toggle", "storage", toggle_data},
        {"system.data.clear", "storage", clear_data},
        {"system.history.add", "storage", add_history},
        {"system.settings.set", "settings", set_settings},
        {"system.update.restart", "settings", restart_update},
        {"system.clock.edit", "settings", edit_clock},
        {"system.wifi.scan", "wifi", scan_wifi},
        {"system.wifi.join", "wifi", join_wifi},
        {"system.wifi.remove", "wifi", remove_wifi},
        {"system.apps.open", "apps", open_app},
        {"system.apps.install", "apps", install_app},
        {"system.apps.remove", "apps", remove_app},
        {"system.apps.sync", "apps", sync_apps},
        {"system.account.refresh", "pairing", refresh_account},
        {"system.account.pair", "pairing", enter_code},
        {"system.account.release", "pairing", release_account},
    };
    for (int i = 0; i < sizeof(calls) / sizeof(calls[0]); i++) {
        if (strcmp(calls[i].id, id) == 0) {
            if (calls[i].permission && !may(app, calls[i].permission)) {
                ESP_LOGW(TAG, "%s may not use %s", app->id, id);
                return "This app does not have the permission for that.";
            }
            return calls[i].run(app, params);
        }
    }
    ESP_LOGW(TAG, "there is no %s", id);
    return "This needs a newer system.";
}

// ---- Values ----

static void add_text(cJSON *object, const char *key, const char *text)
{
    cJSON_AddItemToObject(object, key, cJSON_CreateString(text));
}

static void add_clock(cJSON *data)
{
    cJSON *clock = cJSON_AddObjectToObject(data, "clock");
    bool set = box_clock_is_set();
    struct tm now = box_clock_now();
    char time[8] = "", date[24] = "", weekday[12] = "";
    if (set) {
        strftime(weekday, sizeof(weekday), "%A", &now);
        strftime(time, sizeof(time), "%H:%M", &now);
        strftime(date, sizeof(date), "%e %b %Y", &now);
    }
    cJSON_AddBoolToObject(clock, "set", set);
    add_text(clock, "time", time);
    add_text(clock, "weekday", weekday);
    add_text(clock, "date", date[0] == ' ' ? date + 1 : date);
    cJSON_AddBoolToObject(clock, "automatic", timekeeper_is_automatic());
    add_text(clock, "zone", timekeeper_place());
    add_text(clock, "todo", timekeeper_todo());
}

static void add_battery(cJSON *data)
{
    static box_battery_t battery;
    static bool plugged_in;
    static uint32_t read_at;
    if (read_at == 0 || lv_tick_elaps(read_at) > BATTERY_MS) {
        battery = box_battery_read();
        plugged_in = box_power_is_external();
        read_at = LV_MAX(lv_tick_get(), 1);
    }
    cJSON *object = cJSON_AddObjectToObject(data, "battery");
    cJSON_AddBoolToObject(object, "present", battery.present);
    cJSON_AddBoolToObject(object, "charging", battery.present && battery.charging);
    cJSON_AddNumberToObject(object, "percent", battery.percent);
    cJSON_AddBoolToObject(object, "plugged_in", plugged_in);
}

static void add_motion(cJSON *data)
{
    static const char *const sides[] = {"top", "right", "bottom", "left"};
    cJSON *motion = cJSON_AddObjectToObject(data, "motion");
    add_text(motion, "up", sides[box_motion_quarter()]);
    cJSON_AddBoolToObject(motion, "face_down", box_motion_is_face_down());
}

static void add_microphone(cJSON *data, const app_t *app)
{
    if (runtime_is_in_front(app) && !app->code) { // a module switches it on itself. Off again when the app is closed
        box_microphone_listen(true);
    }
    cJSON_AddNumberToObject(cJSON_AddObjectToObject(data, "microphone"), "level", box_microphone_level());
}

static void add_timer(cJSON *data, const char *app)
{
    const countdown_t *countdown = find_timer(app);
    cJSON *timer = cJSON_AddObjectToObject(data, "timer");
    char text[16] = "";
    int64_t left_us = countdown == NULL ? 0 : countdown->paused ? countdown->left_us : countdown->end_us - esp_timer_get_time();
    int left = LV_MAX((left_us + 999999) / 1000000, 0);
    if (left >= 3600) {
        snprintf(text, sizeof(text), "%d:%02d:%02d", left / 3600, left / 60 % 60, left % 60);
    } else {
        snprintf(text, sizeof(text), "%d:%02d", left / 60, left % 60);
    }
    cJSON_AddBoolToObject(timer, "active", countdown != NULL);
    cJSON_AddBoolToObject(timer, "running", countdown && !countdown->paused);
    cJSON_AddBoolToObject(timer, "paused", countdown && countdown->paused);
    add_text(timer, "remaining", text);
    cJSON_AddNumberToObject(timer, "left", left);
    cJSON_AddNumberToObject(timer, "total", countdown ? countdown->total : 1);
    add_text(timer, "label", countdown ? countdown->label : "");
}

static void add_saved(cJSON *data, const app_t *app)
{
    const cJSON *start = cJSON_GetObjectItemCaseSensitive(app->package, "data"), *item;
    cJSON *values = cJSON_IsObject(start) ? cJSON_Duplicate(start, true) : cJSON_CreateObject();
    cJSON_AddItemToObject(data, "data", values);
    cJSON_ArrayForEach(item, app->data) {
        if (item->string[0] != '$') {
            put(values, item->string, cJSON_Duplicate(item, true));
        }
    }
}

// The last week, today first
static void add_history_days(cJSON *data, const app_t *app)
{
    static const char *const weekdays[] = {"Sunday",   "Monday", "Tuesday", "Wednesday",
                                           "Thursday", "Friday", "Saturday"};
    cJSON *all = cJSON_AddObjectToObject(data, "history");
    int today = box_clock_day();
    const cJSON *series;
    cJSON_ArrayForEach(series, cJSON_GetObjectItemCaseSensitive(app->data, HISTORY)) {
        cJSON *shown = cJSON_AddObjectToObject(all, series->string);
        cJSON *days = cJSON_AddArrayToObject(shown, "days");
        double most = 1;
        for (int i = 0; i < DAYS; i++) {
            char key[12];
            snprintf(key, sizeof(key), "%d", today - i);
            const cJSON *count = cJSON_GetObjectItemCaseSensitive(series, key);
            double value = cJSON_IsNumber(count) ? count->valuedouble : 0;
            most = LV_MAX(most, value);
            if (i == 0) {
                cJSON_AddNumberToObject(shown, "today", value);
            }
            cJSON *day = cJSON_CreateObject();
            add_text(day, "name", i == 0 ? "Today" : i == 1 ? "Yesterday" : weekdays[(today - i + 4) % 7]); // 1970 began on a Thursday
            cJSON_AddNumberToObject(day, "value", value);
            cJSON_AddItemToArray(days, day);
        }
        cJSON_AddNumberToObject(shown, "most", most);
    }
}

static void add_app(cJSON *all, cJSON *by_id, const char *id, const char *name, int version, size_t size, bool system,
                    bool store)
{
    char text[48];
    cJSON *app = cJSON_CreateObject();
    add_text(app, "id", id);
    add_text(app, "name", name);
    cJSON_AddNumberToObject(app, "version", version);
    snprintf(text, sizeof(text), "%u KB", (unsigned)(size + 1023) / 1024);
    add_text(app, "size", text);
    cJSON_AddBoolToObject(app, "system", system);
    cJSON_AddBoolToObject(app, "store", store);
    snprintf(text, sizeof(text), RUNTIME_ICON "%s", id);
    add_text(app, "icon", text);
    cJSON_AddItemToArray(all, app);
    cJSON_AddItemToObject(by_id, id, cJSON_Duplicate(app, true));
}

// All but the launcher itself
static void add_apps(cJSON *data)
{
    cJSON *apps = cJSON_AddObjectToObject(data, "apps");
    cJSON *all = cJSON_AddArrayToObject(apps, "all"), *by_id = cJSON_AddObjectToObject(apps, "by_id");
    for (int i = 0; i < packages_count(); i++) {
        const package_t *p = packages_get(i);
        if (strcmp(p->id, "home") != 0) {
            add_app(all, by_id, p->id, p->name, p->version, p->size, p->system, p->downloaded);
        }
    }
    for (int i = 0; i < apps_count(); i++) {
        const manifest_t *module = apps_get(i);
        if (packages_find(module->id) == NULL) {
            add_app(all, by_id, module->id, module->name, module->version, module->size, false, module->from_store);
        }
    }
}

cJSON *system_get_data(const app_t *app, const cJSON *route)
{
    cJSON *data = cJSON_CreateObject();
    add_clock(data);
    add_battery(data);
    cJSON *network = cJSON_AddObjectToObject(data, "network");
    cJSON_AddBoolToObject(network, "online", box_is_online());
    cJSON_AddBoolToObject(network, "set_up", wifi_is_set_up());
    if (may(app, "motion")) {
        add_motion(data);
    }
    if (may(app, "microphone")) {
        add_microphone(data, app);
    }
    if (may(app, "listen")) {
        cJSON_AddItemToObject(data, "listen", listen_describe());
    }
    cJSON *about = cJSON_AddObjectToObject(data, "app");
    add_text(about, "id", app->id);
    add_text(about, "name", app->name);
    cJSON_AddNumberToObject(about, "version", app->version);
    cJSON *account = cJSON_AddObjectToObject(data, "account");
    cJSON_AddBoolToObject(account, "paired", account_owner()[0] != '\0');
    if (route) {
        cJSON_AddItemToObject(data, "route", cJSON_Duplicate(route, true));
    }
    if (may(app, "account")) {
        add_text(account, "owner", account_owner());
    }
    if (may(app, "timer")) {
        add_timer(data, app->id);
    }
    if (may(app, "storage")) {
        add_saved(data, app);
        add_history_days(data, app);
    }
    if (may(app, "settings")) {
        cJSON *settings = cJSON_AddObjectToObject(data, "settings");
        cJSON_AddNumberToObject(settings, "volume", box_sound_volume());
        cJSON_AddNumberToObject(settings, "brightness", box_screen_brightness());
        cJSON_AddBoolToObject(settings, "always_on", box_screen_always_on());
        cJSON_AddBoolToObject(settings, "auto_turn", box_screen_auto_turn());
        cJSON_AddBoolToObject(settings, "auto_time", timekeeper_is_on());
        cJSON *device = cJSON_AddObjectToObject(data, "device");
        char text[24];
        add_text(device, "firmware", esp_app_get_description()->version);
        snprintf(text, sizeof(text), "%.1f MB", apps_free_kb() / 1024.0);
        add_text(device, "free", text);
        add_text(device, "update", update_ready());
    }
    if (may(app, "wifi")) {
        cJSON_AddItemToObject(data, "wifi", wifi_describe());
    }
    if (may(app, "apps")) {
        add_apps(data);
    }
    if (may(app, "pairing")) {
        cJSON *pairing = cJSON_AddObjectToObject(data, "pairing");
        add_text(pairing, "code", account_code());
        cJSON_AddBoolToObject(pairing, "busy", account_is_busy());
        add_text(pairing, "problem", wifi_is_set_up() ? account_problem() : ""); // else the page says that itself
    }
    if (app->code) {
        app->code->fill((box_values_t *)data);
    }
    return data;
}

// What native modules put into their screens. box_values_t is a cJSON, which box.h does not mention

static void put_value(box_values_t *values, const char *key, cJSON *value) { put((cJSON *)values, key, value); }

void box_put_int(box_values_t *values, const char *key, int value) { put_value(values, key, cJSON_CreateNumber(value)); }
void box_put_bool(box_values_t *values, const char *key, bool value) { put_value(values, key, cJSON_CreateBool(value)); }
void box_put_text(box_values_t *values, const char *key, const char *text) { put_value(values, key, cJSON_CreateString(text)); }

box_values_t *box_put_list(box_values_t *values, const char *key)
{
    cJSON *list = cJSON_CreateArray();
    put_value(values, key, list);
    return (box_values_t *)list;
}

box_values_t *box_put_values(box_values_t *values, const char *key)
{
    cJSON *object = cJSON_CreateObject();
    put_value(values, key, object);
    return (box_values_t *)object;
}

box_values_t *box_add_item(box_values_t *list)
{
    cJSON *item = cJSON_CreateObject();
    cJSON_AddItemToArray((cJSON *)list, item);
    return (box_values_t *)item;
}

// Without a key, the value itself
static const cJSON *value_of(const box_values_t *values, const char *key)
{
    return key ? cJSON_GetObjectItemCaseSensitive((const cJSON *)values, key) : (const cJSON *)values;
}

int box_get_int(const box_values_t *values, const char *key, int fallback) { return to_number(value_of(values, key), fallback); }

bool box_get_bool(const box_values_t *values, const char *key, bool fallback)
{
    const cJSON *item = value_of(values, key);
    return cJSON_IsBool(item) ? cJSON_IsTrue(item) : fallback;
}

const char *box_get_text(const box_values_t *values, const char *key)
{
    const char *text = cJSON_GetStringValue(value_of(values, key));
    return text ? text : "";
}

const box_values_t *box_get_values(const box_values_t *values, const char *key)
{
    const cJSON *item = value_of(values, key);
    return cJSON_IsObject(item) || cJSON_IsArray(item) ? (const box_values_t *)item : NULL;
}

const box_values_t *box_get_first(const box_values_t *list)
{
    return list ? (const box_values_t *)((const cJSON *)list)->child : NULL;
}

const box_values_t *box_get_next(const box_values_t *entry) { return (const box_values_t *)((const cJSON *)entry)->next; }

box_values_t *box_values_new(void) { return (box_values_t *)cJSON_CreateObject(); }
void box_values_free(box_values_t *values) { cJSON_Delete((cJSON *)values); }
char *box_values_write(const box_values_t *values) { return cJSON_PrintUnformatted((const cJSON *)values); }
box_values_t *box_values_read(const char *json) { return (box_values_t *)cJSON_Parse(json); }

void system_refresh(const app_t *app, const char *key)
{
    if (strcmp(key, "pairing") == 0 && may(app, "pairing") && !account_is_busy()) {
        account_refresh();
    } else if (strcmp(key, "wifi") == 0 && may(app, "wifi")) {
        wifi_scan();
    }
}

const cJSON *system_live(const app_t *app, const char *path)
{
    static cJSON *loudness;
    if (strncmp(path, "listen.", 7) == 0) {
        return may(app, "listen") ? listen_live(path + 7) : NULL;
    }
    if (strcmp(path, "microphone.level") == 0 && may(app, "microphone")) {
        loudness = loudness ? loudness : cJSON_CreateNumber(0);
        cJSON_SetNumberValue(loudness, box_microphone_level());
        return loudness;
    }
    return NULL;
}

void system_init(void)
{
    lv_timer_create(on_second, 500, NULL);
}
