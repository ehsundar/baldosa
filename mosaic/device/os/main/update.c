#include "update.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "box_system.h"
#include "esp_app_desc.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "net.h"
#include "runtime.h"
#include "sync.h"

#define BATTERY_MIN 30    // percent, unless it is charging
#define PROVE_MS    60000 // a new system has to run for this long, and is asked again as often
#define INSTALLING  "update_to" // the version that should run after the next start

static const char *TAG = "update";
static char failed[32];
static bool running;

// ---- Proving itself ----

static bool is_on_trial(void)
{
    esp_ota_img_states_t state;
    return esp_ota_get_state_partition(esp_ota_get_running_partition(), &state) == ESP_OK
           && state == ESP_OTA_IMG_PENDING_VERIFY;
}

// A system that cannot reach the bucket could never be repaired over the internet, so it is not good enough. Without
// a known network that cannot be told, and running this long has to do.
static void prove_job(void *timer)
{
    if (!is_on_trial()) {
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

void update_init(void)
{
    const char *version = esp_app_get_description()->version;
    char expected[sizeof(failed)];
    box_shared_get_text(INSTALLING, expected, sizeof(expected), "");
    if (is_on_trial()) {
        ESP_LOGI(TAG, "version %s is on trial", version);
        lv_timer_create(on_prove, PROVE_MS, NULL);
    } else if (expected[0]) {
        // Flashing over USB also clears the record of the failure, and then there is nothing to tell
        if (strcmp(expected, version) != 0 && esp_ota_get_last_invalid_partition()) {
            strlcpy(failed, expected, sizeof(failed));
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
    box_battery_t battery = box_battery_read();
    if (battery.present && !battery.charging && battery.percent < BATTERY_MIN) {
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
