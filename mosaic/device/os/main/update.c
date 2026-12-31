#include "update.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "box_system.h"
#include "cJSON.h"
#include "esp_app_desc.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "listen.h"
#include "net.h"
#include "runtime.h"
#include "sync.h"
#include "system.h"

#define BATTERY_MIN 30    // percent, unless it is charging
#define PROVE_MS    60000 // a new system has to run for this long, and is asked again as often
#define INSTALLING  "update_to" // the version that should run after the next start
#define BAD         "update_bad" // "VERSION TIMES": one that did not work
#define ATTEMPTS    2
#define ASK_MS      1000

static const char *TAG = "update";
static char failed[32];
static bool running;
static char ready[32], notes[160];
static bool ask; // about the restart

static void restart(void *unused);

// ---- Proving itself ----

bool update_is_on_trial(void)
{
    esp_ota_img_states_t state;
    return esp_ota_get_state_partition(esp_ota_get_running_partition(), &state) == ESP_OK
           && state == ESP_OTA_IMG_PENDING_VERIFY;
}

bool update_is_busy(void) { return running || update_is_on_trial(); }

// A system that cannot reach the bucket could never be repaired over the internet, so it is not good enough. Without
// a known network that cannot be told, and running this long has to do.
static void prove_job(void *timer)
{
    if (!update_is_on_trial()) {
        return; // an earlier job was slow, and has deleted the timer
    }
    box_wifi_result_t wifi = box_wifi_connect();
    bool good = wifi == BOX_WIFI_NONE_SAVED || wifi == BOX_WIFI_NOT_IN_RANGE
                || (wifi == BOX_WIFI_CONNECTED && sync_run() >= 0);
    if (!good) {
        ESP_LOGW(TAG, "the bucket cannot be reached: still on trial");
        return;
    }
    esp_err_t error = esp_ota_mark_app_valid_cancel_rollback();
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "cannot be accepted: %s", esp_err_to_name(error));
        return;
    }
    ESP_LOGI(TAG, "version %s is accepted", esp_app_get_description()->version);
    box_lock();
    lv_timer_delete(timer);
    box_shared_set_text(INSTALLING, "");
    box_unlock();
}

static void on_prove(lv_timer_t *timer)
{
    net_start(prove_job, timer);
}

// How often `version` has not worked
static int failures(const char *version)
{
    char text[48], bad[32];
    int times = 0;
    box_shared_get_text(BAD, text, sizeof(text), "");
    return sscanf(text, "%31s %d", bad, &times) == 2 && strcmp(bad, version) == 0 ? times : 0;
}

static void remember_failure(void)
{
    char text[sizeof(failed) + 16];
    snprintf(text, sizeof(text), "%s %d", failed, failures(failed) + 1);
    box_shared_set_text(BAD, text);
}

// Not over a dialog, and not while nobody is there
static void on_ask(lv_timer_t *timer)
{
    if (ask && lv_obj_get_child_count(lv_layer_top()) == 0 && box_screen_idle_ms() < 30000 && !system_has_timer() && !listen_is_on()) {
        ask = false;
        char title[64], message[256];
        snprintf(title, sizeof(title), "Version %s is ready", ready);
        snprintf(message, sizeof(message), "%s%sRestart now, or it starts with the device next time.", notes,
                 notes[0] ? ".\n" : "");
        ui_offer(title, message, "Later", "Restart", restart, NULL);
    }
}

void update_init(void)
{
    lv_timer_create(on_ask, ASK_MS, NULL);
    const char *version = esp_app_get_description()->version;
    char expected[sizeof(failed)];
    box_shared_get_text(INSTALLING, expected, sizeof(expected), "");
    if (update_is_on_trial()) {
        ESP_LOGI(TAG, "version %s is on trial", version);
        lv_timer_create(on_prove, PROVE_MS, NULL);
    } else if (expected[0]) {
        // Flashing over USB also clears the record of the failure, and then there is nothing to tell
        if (strcmp(expected, version) != 0 && esp_ota_get_last_invalid_partition()) {
            strlcpy(failed, expected, sizeof(failed));
            remember_failure();
            ESP_LOGE(TAG, "version %s did not work, back to %s", failed, version);
        }
        box_shared_set_text(INSTALLING, "");
    }
}

const char *update_failed(void) { return failed[0] ? failed : NULL; }

// ---- Installing ----

static bool write_piece(void *handle, const void *data, size_t size)
{
    esp_err_t error = esp_ota_write(*(esp_ota_handle_t *)handle, data, size);
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "not written: %s", esp_err_to_name(error));
    }
    return error == ESP_OK;
}

// Returns NULL once the next start is into the new system, or what went wrong. The running one is never touched.
static const char *install(const char *url)
{
    const esp_partition_t *place = esp_ota_get_next_update_partition(NULL);
    esp_ota_handle_t handle;
    // Erases as it goes: 3 MB at once would hold up everything for seconds
    esp_err_t error = esp_ota_begin(place, OTA_WITH_SEQUENTIAL_WRITES, &handle);
    if (error != ESP_OK) {
        return error == ESP_ERR_OTA_ROLLBACK_INVALID_STATE ? "The last update has not proved itself yet."
                                                           : "There is no room for the update.";
    }
    net_answer_t answer = net_request(&(net_request_t){.url = url, .receive = write_piece, .arg = &handle});
    free(answer.data);
    if (answer.status != 200) {
        esp_ota_abort(handle);
        return "The download failed.";
    }
    error = esp_ota_end(handle); // checks that it is whole, and its signature
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "refused: %s", esp_err_to_name(error));
        return "The update is damaged or not from us.";
    }
    esp_app_desc_t next;
    const esp_app_desc_t *now = esp_app_get_description();
    if (esp_ota_get_partition_description(place, &next) != ESP_OK
        || strncmp(next.project_name, now->project_name, sizeof(next.project_name)) != 0) {
        return "This is not a system for mosaic.";
    }
    box_lock();
    box_shared_set_text(INSTALLING, next.version);
    box_unlock();
    if (esp_ota_set_boot_partition(place) != ESP_OK) {
        box_lock();
        box_shared_set_text(INSTALLING, "");
        box_unlock();
        return "The update could not be started.";
    }
    ESP_LOGI(TAG, "version %s replaces %s", next.version, now->version);
    return NULL;
}

static const char *text_of(const cJSON *json, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, key));
    return text ? text : "";
}

static bool battery_is_low(void)
{
    box_battery_t battery = box_battery_read();
    return battery.present && !box_power_is_external() && battery.percent < BATTERY_MIN;
}

// What the bucket offers, if it should replace the running system. Free the result.
static cJSON *find_newer(bool asked)
{
    char url[224];
    box_lock();
    box_shared_get_text("firmware", url, sizeof(url), "");
    box_unlock();
    if (!url[0]) {
        return NULL; // no server has said yet where to look
    }
    net_answer_t answer = net_request(&(net_request_t){.url = url});
    cJSON *latest = answer.status == 200 && answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    free(answer.data);
    const cJSON *version = cJSON_GetObjectItemCaseSensitive(latest, "version");
    const char *now = esp_app_get_description()->version;
    bool development = strstr(now, "-dev") != NULL;
    char number[12] = "";
    if (cJSON_IsNumber(version)) {
        snprintf(number, sizeof(number), "%d", version->valueint);
    }
    box_lock();
    bool wanted = number[0] && text_of(latest, "url")[0]
                  && (development ? asked && version->valueint >= atoi(now) : version->valueint > atoi(now))
                  && (asked || failures(number) < ATTEMPTS);
    box_unlock();
    if (!wanted) {
        cJSON_Delete(latest);
        return NULL;
    }
    return latest;
}

bool update_check(bool asked)
{
    if (update_is_on_trial()) {
        return false; // the place for the next one still has the system to go back to
    }
    cJSON *latest = find_newer(asked);
    if (latest == NULL) {
        return false;
    }
    char number[12];
    snprintf(number, sizeof(number), "%d", cJSON_GetObjectItemCaseSensitive(latest, "version")->valueint);
    box_lock();
    bool present = strcmp(ready, number) == 0;
    bool low = battery_is_low();
    bool may = !running && !low;
    running |= may && !present;
    box_unlock();
    if (!present && may) {
        ESP_LOGI(TAG, "downloading version %s", number);
        const char *problem = install(text_of(latest, "url"));
        box_lock();
        running = false;
        if (problem) {
            ESP_LOGE(TAG, "version %s: %s", number, problem);
            ready[0] = '\0';
        } else {
            strlcpy(ready, number, sizeof(ready));
            strlcpy(notes, text_of(latest, "notes"), sizeof(notes));
            present = true;
            runtime_refresh();
        }
        box_unlock();
    }
    cJSON_Delete(latest);
    box_lock();
    ask = present;
    if (asked && low) {
        ui_alert("Not updated", "Charge the battery first.");
    }
    box_unlock();
    return present;
}

const char *update_ready(void) { return ready; }

static void restart_job(void *unused) { esp_restart(); }

// After what the network is busy with, such as reporting what was shown
static void restart(void *unused)
{
    runtime_wait(true);
    if (!net_start(restart_job, NULL)) {
        esp_restart();
    }
}

void update_restart(void)
{
    if (ready[0]) {
        restart(NULL);
    }
}

static void install_job(void *arg)
{
    char *url = arg;
    const char *problem = net_join();
    if (problem == NULL) {
        problem = install(url);
    }
    free(url);
    if (problem == NULL) {
        esp_restart();
    }
    ESP_LOGE(TAG, "%s", problem);
    box_lock();
    running = false;
    runtime_wait(false);
    ui_alert("Not updated", problem);
    box_unlock();
}

void update_start(const char *url)
{
    if (running) {
        return;
    }
    if (battery_is_low()) {
        ui_alert("Not updated", "Charge the battery first.");
        return;
    }
    char *copy = strdup(url);
    if (copy) {
        running = true;
        runtime_wait(true);
        net_start(install_job, copy);
    }
}
