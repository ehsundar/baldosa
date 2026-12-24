#include "box_private.h"

#include <string.h>
#include "esp_log.h"
#include "nvs_flash.h"

#define SHARED ".shared" // app ids cannot contain a dot, so this never clashes with one

static const char *TAG = "store";
static nvs_handle_t app_store, shared_store; // 0 if unavailable: reads give defaults, writes are lost

static nvs_handle_t open_store(const char *name)
{
    nvs_handle_t handle = 0;
    esp_err_t error = nvs_open(name, NVS_READWRITE, &handle);
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "cannot open '%s': %s", name, esp_err_to_name(error));
    }
    return handle;
}

void box_store_init(void)
{
    // Do not erase on failure as ESP-IDF examples do: that would silently lose everyone's data.
    esp_err_t error = nvs_flash_init();
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "settings will not be saved: %s", esp_err_to_name(error));
        return;
    }
    shared_store = open_store(SHARED);
}

void box_store_select(const char *app)
{
    if (app_store) {
        nvs_close(app_store);
    }
    app_store = app ? open_store(app) : 0;
}

void box_app_forget(const char *id)
{
    box_file_forget(id);
    nvs_handle_t store = open_store(id);
    if (store) {
        if (nvs_erase_all(store) != ESP_OK || nvs_commit(store) != ESP_OK) {
            ESP_LOGE(TAG, "data of '%s' not deleted", id);
        }
        nvs_close(store);
    }
}

static int get_int(nvs_handle_t store, const char *key, int fallback)
{
    int32_t value = fallback;
    if (store) {
        nvs_get_i32(store, key, &value);
    }
    return value;
}

static void finish_write(nvs_handle_t store, const char *key, esp_err_t error)
{
    if (error == ESP_OK) {
        error = nvs_commit(store);
    }
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "'%s' not saved: %s", key, esp_err_to_name(error));
    }
}

static void set_int(nvs_handle_t store, const char *key, int value)
{
    finish_write(store, key, nvs_set_i32(store, key, value));
}

void box_shared_get_text(const char *key, char *text, size_t size, const char *fallback)
{
    size_t length = size;
    if (!shared_store || nvs_get_str(shared_store, key, text, &length) != ESP_OK) {
        strlcpy(text, fallback, size);
    }
}

void box_shared_set_text(const char *key, const char *text)
{
    finish_write(shared_store, key, nvs_set_str(shared_store, key, text));
}

int box_store_get_int(const char *key, int fallback) { return get_int(app_store, key, fallback); }
void box_store_set_int(const char *key, int value) { set_int(app_store, key, value); }
int box_shared_get_int(const char *key, int fallback) { return get_int(shared_store, key, fallback); }
void box_shared_set_int(const char *key, int value) { set_int(shared_store, key, value); }

bool box_store_get_blob(const char *key, void *data, size_t size)
{
    size_t stored = 0;
    return app_store && nvs_get_blob(app_store, key, NULL, &stored) == ESP_OK && stored == size
           && nvs_get_blob(app_store, key, data, &stored) == ESP_OK;
}

void box_store_set_blob(const char *key, const void *data, size_t size)
{
    finish_write(app_store, key, nvs_set_blob(app_store, key, data, size));
}

void box_store_forget(void)
{
    if (app_store) {
        finish_write(app_store, "everything", nvs_erase_all(app_store));
    }
}
