#include "box_private.h"

#include "esp_app_desc.h"
#include "esp_log.h"
#include "nvs_flash.h"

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
    // Do not erase on failure as ESP-IDF examples do: the original firmware keeps its settings here.
    esp_err_t error = nvs_flash_init();
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "settings will not be saved: %s", esp_err_to_name(error));
        return;
    }
    char name[NVS_KEY_NAME_MAX_SIZE];
    strlcpy(name, esp_app_get_description()->project_name, sizeof(name));
    app_store = open_store(name);
    shared_store = open_store("mosaic");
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
    finish_write(app_store, "everything", nvs_erase_all(app_store));
}
