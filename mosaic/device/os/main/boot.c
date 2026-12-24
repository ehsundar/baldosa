#include "boot.h"

#include <stdio.h>
#include "account.h"
#include "box_system.h"
#include "cJSON.h"
#include "esp_app_desc.h"
#include "esp_log.h"
#include "esp_system.h"
#include "net.h"
#include "notify.h"
#include "sync.h"
#include "system.h"
#include "update.h"

#define MODEL       "esp32-s3-touch-amoled-2.16"
#define RETRY_MS    60000 // without a network, then twice as long each time
#define RETRY_MAX   (16 * 60000)
#define EVERY_DAY   (24 * 3600 * 1000)

static const char *TAG = "boot";
static uint32_t retry_ms = RETRY_MS;
static bool running, done; // with the LVGL lock

static const char *reason(void)
{
    switch (esp_reset_reason()) {
    case ESP_RST_POWERON: return "power_on";
    case ESP_RST_SW: return update_is_on_trial() ? "update" : "restart";
    case ESP_RST_PANIC:
    case ESP_RST_INT_WDT:
    case ESP_RST_TASK_WDT:
    case ESP_RST_WDT: return "crash";
    default: return "other";
    }
}

// So that it is known which device was on when, and with what
static void report_start(void)
{
    cJSON *start = cJSON_CreateObject();
    cJSON_AddStringToObject(start, "model", MODEL);
    cJSON_AddStringToObject(start, "firmware", esp_app_get_description()->version);
    cJSON_AddNumberToObject(start, "api", SYSTEM_API);
    cJSON_AddStringToObject(start, "reason", reason());
    if (update_failed()) {
        cJSON_AddStringToObject(start, "failed_update", update_failed());
    }
    char *body = cJSON_PrintUnformatted(start);
    cJSON_Delete(start);
    net_answer_t answer = net_request(
        &(net_request_t){.method = "POST", .url = "/mosaic/api/v1/device/starts", .body = body, .as_device = true});
    cJSON_free(body);
    free(answer.data);
}

static void daily_job(void *unused)
{
    if (net_join() == NULL) {
        sync_run();
        update_check(false);
    }
}

static void on_day(lv_timer_t *timer) { net_start(daily_job, NULL); }

static void on_retry(lv_timer_t *timer) { boot_start(); }

static void boot_job(void *unused)
{
    const char *problem = net_join();
    if (problem) {
        ESP_LOGW(TAG, "%s", problem);
        box_lock();
        lv_timer_set_repeat_count(lv_timer_create(on_retry, retry_ms, NULL), 1);
        retry_ms = LV_MIN(retry_ms * 2, RETRY_MAX);
        running = false;
        box_unlock();
        return;
    }
    bool registered = account_register();
    if (registered) {
        report_start();
    }
    sync_with(registered);
    box_lock();
    done = true;
    notify_check();
    lv_timer_create(on_day, EVERY_DAY, NULL);
    box_unlock();
    update_check(false); // last, because the download takes a while
}

void boot_start(void)
{
    if (running || done) { // a network was added while this was waiting for another attempt
        return;
    }
    char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE];
    if (box_wifi_names(names) > 0) {
        running = net_start(boot_job, NULL);
    } else { // one may be saved over USB later
        lv_timer_set_repeat_count(lv_timer_create(on_retry, RETRY_MS, NULL), 1);
    }
}
