#include "store.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "apps.h"
#include "box_system.h"
#include "cJSON.h"
#include "esp_crt_bundle.h"
#include "esp_heap_caps.h"
#include "esp_http_client.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "pages.h"

#define CATALOG_MAX (1024 * 1024)

static const char *TAG = "store";

// All of these are protected by the LVGL lock
static manifest_t *catalog;
static int count;
static const char *message = ""; // shown instead of the list while the catalogue is not there
static lv_obj_t *content;        // valid while the page exists
static bool task_running, reload;
static char wanted[16]; // app to install, or empty. One at a time.
static int percent;

// ---- Download ----

// Returns a buffer in PSRAM, or NULL.
static uint8_t *download(const char *file, size_t limit, size_t *size, void (*on_progress)(int percent))
{
    char url[256], base[160];
    box_lock();
    box_shared_get_text("store", base, sizeof(base), "");
    box_unlock();
    snprintf(url, sizeof(url), "%s/%s", base, file);
    esp_http_client_config_t config = {
        .url = url, .timeout_ms = 10000, .crt_bundle_attach = esp_crt_bundle_attach, .buffer_size = 4096,
    };
    esp_http_client_handle_t client = base[0] ? esp_http_client_init(&config) : NULL;
    if (client == NULL) {
        return NULL;
    }

    uint8_t *data = NULL;
    size_t done = 0;
    int64_t length = esp_http_client_open(client, 0) == ESP_OK ? esp_http_client_fetch_headers(client) : -1;
    int status = esp_http_client_get_status_code(client);
    if (status == 200 && length > 0 && length <= limit) {
        data = heap_caps_malloc(length, MALLOC_CAP_SPIRAM);
    }
    while (data && done < length) {
        int received = esp_http_client_read(client, (char *)data + done, LV_MIN(length - done, 4096));
        if (received <= 0) {
            break;
        }
        done += received;
        if (on_progress) {
            on_progress(done * 100 / length);
        }
    }
    esp_http_client_cleanup(client);
    ESP_LOGI(TAG, "%s: status %d, %u of %d bytes", url, status, (unsigned)done, (int)length);
    if (data && done < length) {
        free(data);
        data = NULL;
    }
    *size = done;
    return data;
}

// ---- Work in the background ----

static void show_message(const char *text)
{
    box_lock();
    message = text;
    store_page_refresh();
    box_unlock();
}

static const char *join_wifi(void)
{
    switch (box_wifi_connect()) {
    case BOX_WIFI_CONNECTED: return NULL;
    case BOX_WIFI_NONE_SAVED: return "No Wi-Fi network is saved.";
    case BOX_WIFI_NOT_IN_RANGE: return "No saved Wi-Fi network is in range.";
    default: return "Could not join the Wi-Fi network.";
    }
}

static const char *load_catalog(void)
{
    const char *problem = join_wifi();
    if (problem) {
        return problem;
    }
    size_t size;
    uint8_t *data = download("catalog.json", CATALOG_MAX, &size, NULL);
    if (data == NULL) {
        return "The store cannot be reached.";
    }
    cJSON *json = cJSON_ParseWithLength((char *)data, size);
    free(data);
    const cJSON *list = cJSON_GetObjectItemCaseSensitive(json, "apps"), *item;
    int total = cJSON_GetArraySize(list), valid = 0;
    manifest_t *loaded = heap_caps_malloc(LV_MAX(total, 1) * sizeof(*loaded), MALLOC_CAP_SPIRAM);
    bool usable = cJSON_IsArray(list) && loaded;
    if (usable) {
        cJSON_ArrayForEach(item, list) {
            if (manifest_parse(item, &loaded[valid]) && loaded[valid].sha256[0] && loaded[valid].file[0]) {
                valid++;
            } else {
                ESP_LOGW(TAG, "skipped an invalid entry");
            }
        }
    }
    cJSON_Delete(json);
    if (!usable) {
        free(loaded);
        return "The store cannot be read.";
    }
    box_lock();
    free(catalog);
    catalog = loaded;
    count = valid;
    message = valid ? "" : "The store is empty.";
    pages_refresh();
    box_unlock();
    return NULL;
}

static void on_progress(int value)
{
    box_lock();
    if (value != percent) {
        percent = value;
        app_page_show_progress();
    }
    box_unlock();
}

static const char *install(const manifest_t *app)
{
    const char *problem = join_wifi();
    if (problem) {
        return problem;
    }
    size_t size;
    uint8_t *package = download(app->file, PACKAGE_MAX, &size, on_progress);
    problem = package ? apps_install(package, size, app->sha256) : "The download failed.";
    free(package);
    return problem;
}

// Lives while the store is open or something is being installed. The radio is only on during that time.
static void store_task(void *unused)
{
    manifest_t *app = heap_caps_malloc(sizeof(*app), MALLOC_CAP_SPIRAM);
    for (;;) {
        box_lock();
        bool load = reload, open = content != NULL;
        reload = false;
        const manifest_t *entry = wanted[0] ? store_find(wanted) : NULL;
        bool get = app && entry;
        if (get) {
            *app = *entry;
        } else {
            wanted[0] = '\0';
        }
        box_unlock();

        if (load) {
            const char *problem = load_catalog();
            if (problem) {
                show_message(problem);
            }
        } else if (get) {
            const char *problem = install(app);
            box_lock();
            wanted[0] = '\0';
            pages_refresh();
            if (problem) {
                char title[48];
                snprintf(title, sizeof(title), "%s not installed", app->name);
                ui_alert(title, problem);
            }
            box_unlock();
        } else if (open) {
            vTaskDelay(pdMS_TO_TICKS(100));
        } else {
            box_wifi_disconnect();
            box_lock();
            bool finished = content == NULL && !wanted[0]; // unless the user came back meanwhile
            task_running = !finished;
            box_unlock();
            if (finished) {
                break;
            }
        }
    }
    free(app);
    vTaskDelete(NULL);
}

static void start_task(void)
{
    if (!task_running) {
        task_running = xTaskCreate(store_task, "store", 10 * 1024, NULL, 3, NULL) == pdPASS;
    }
}

const manifest_t *store_find(const char *id)
{
    for (int i = 0; i < count; i++) {
        if (strcmp(catalog[i].id, id) == 0) {
            return &catalog[i];
        }
    }
    return NULL;
}

void store_install(const char *id)
{
    if (wanted[0]) {
        ui_alert("One at a time", "Another app is still being installed.");
        return;
    }
    strlcpy(wanted, id, sizeof(wanted));
    percent = 0;
    start_task();
}

int store_progress(const char *id)
{
    return strcmp(wanted, id) == 0 ? percent : -1;
}

// ---- Page ----

static void on_deleted(lv_event_t *event)
{
    content = NULL;
}

static void on_app(lv_event_t *event)
{
    int index = (intptr_t)lv_event_get_user_data(event);
    if (index < count) {
        app_page_open(&catalog[index]);
    }
}

static void on_retry(lv_event_t *event)
{
    message = "Loading";
    reload = true;
    start_task();
    // The task redraws the page. Doing it here would delete the button during its own event.
    ui_set_enabled(lv_event_get_target_obj(event), false);
}

void store_page_refresh(void)
{
    if (content == NULL) {
        return;
    }
    lv_obj_clean(content);
    if (message[0]) {
        bool loading = strcmp(message, "Loading") == 0;
        lv_obj_t *text = ui_text(content, &ui_font_body, UI_TEXT_2, message);
        lv_obj_set_width(text, lv_pct(100));
        lv_obj_set_style_text_align(text, LV_TEXT_ALIGN_CENTER, 0);
        lv_obj_set_style_pad_top(text, 80, 0);
        if (!loading) {
            lv_obj_set_width(ui_button(content, "Try again", UI_SURFACE_2, UI_TEXT, on_retry, NULL), lv_pct(100));
        }
        return;
    }
    lv_obj_t *group = ui_group(content, NULL);
    for (int i = 0; i < count; i++) {
        const manifest_t *installed = apps_find(catalog[i].id);
        const char *state = !installed ? "Get" : installed->version < catalog[i].version ? "Update" : "";
        lv_obj_t *row = ui_row(group, catalog[i].name, state, on_app, (void *)(intptr_t)i);
        lv_obj_set_height(row, 104);
        lv_obj_set_style_pad_column(row, UI_GAP, 0);
        lv_obj_move_to_index(tile_create(row, 72, lv_color_hex(catalog[i].color), catalog[i].icon), 0);
    }
}

void store_page_open(void)
{
    content = ui_page_push("Store");
    lv_obj_add_event_cb(content, on_deleted, LV_EVENT_DELETE, NULL);
    if (count == 0) {
        message = "Loading";
    }
    reload = true;
    start_task();
    store_page_refresh();
}
