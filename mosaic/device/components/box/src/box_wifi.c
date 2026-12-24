// Saved networks and joining the best one of them. Apps neither see nor need any of this.
#include "box_private.h"

#include <stdio.h>
#include <string.h>
#include "esp_check.h"
#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "nvs.h"

#define STORE      ".wifi" // app ids cannot contain a dot, so this never clashes with one
#define GOT_IP     BIT0
#define LOST       BIT1
#define TIMEOUT_MS 15000

static const char *TAG = "wifi";

typedef struct {
    char name[BOX_WIFI_NAME_SIZE]; // empty if this place is free
    char password[BOX_WIFI_PASSWORD_SIZE];
} network_t;

// ---- Saved networks ----

// Copies all BOX_WIFI_MAX places. Safe without the lock.
static void load(network_t networks[BOX_WIFI_MAX])
{
    memset(networks, 0, BOX_WIFI_MAX * sizeof(network_t));
    nvs_handle_t store;
    size_t size = BOX_WIFI_MAX * sizeof(network_t);
    if (nvs_open(STORE, NVS_READONLY, &store) == ESP_OK) {
        nvs_get_blob(store, "networks", networks, &size);
        nvs_close(store);
    }
}

static bool save(const network_t networks[BOX_WIFI_MAX])
{
    nvs_handle_t store;
    if (nvs_open(STORE, NVS_READWRITE, &store) != ESP_OK) {
        return false;
    }
    bool saved = nvs_set_blob(store, "networks", networks, BOX_WIFI_MAX * sizeof(network_t)) == ESP_OK
                 && nvs_commit(store) == ESP_OK;
    nvs_close(store);
    return saved;
}

// The place of a network, or -1. An empty name finds a free place.
static int find(const network_t networks[BOX_WIFI_MAX], const char *name)
{
    for (int i = 0; i < BOX_WIFI_MAX; i++) {
        if (strcmp(networks[i].name, name) == 0) {
            return i;
        }
    }
    return -1;
}

bool box_wifi_save(const char *name, const char *password)
{
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    int place = find(networks, name);
    if (place < 0) {
        place = find(networks, "");
    }
    if (place < 0 || name[0] == '\0') {
        return false;
    }
    strlcpy(networks[place].name, name, sizeof(networks[place].name));
    strlcpy(networks[place].password, password, sizeof(networks[place].password));
    return save(networks);
}

bool box_wifi_remove(const char *name)
{
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    int place = name[0] ? find(networks, name) : -1;
    if (place < 0) {
        return false;
    }
    memset(&networks[place], 0, sizeof(network_t));
    return save(networks);
}

int box_wifi_names(char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE])
{
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    int count = 0;
    for (int i = 0; i < BOX_WIFI_MAX; i++) {
        if (networks[i].name[0]) {
            strlcpy(names[count++], networks[i].name, BOX_WIFI_NAME_SIZE);
        }
    }
    return count;
}

void box_wifi_print(void)
{
    char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE];
    int count = box_wifi_names(names);
    for (int i = 0; i < count; i++) {
        printf("%s\n", names[i]);
    }
    printf("%d of %d networks saved\n", count, BOX_WIFI_MAX);
}

// ---- Connection ----

static EventGroupHandle_t events;
static bool radio_on;

static void on_event(void *unused, esp_event_base_t base, int32_t id, void *data)
{
    if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        xEventGroupClearBits(events, LOST);
        xEventGroupSetBits(events, GOT_IP);
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        ESP_LOGI(TAG, "disconnected, reason %d", ((wifi_event_sta_disconnected_t *)data)->reason);
        xEventGroupClearBits(events, GOT_IP);
        xEventGroupSetBits(events, LOST);
    }
}

static esp_err_t start_radio(void)
{
    if (radio_on) {
        return ESP_OK;
    }
    if (events == NULL) {
        ESP_RETURN_ON_ERROR(esp_netif_init(), TAG, "network");
        ESP_RETURN_ON_ERROR(esp_event_loop_create_default(), TAG, "events");
        events = xEventGroupCreate();
        esp_netif_create_default_wifi_sta();
        esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, on_event, NULL);
        esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, on_event, NULL);
    }
    wifi_init_config_t config = WIFI_INIT_CONFIG_DEFAULT();
    ESP_RETURN_ON_ERROR(esp_wifi_init(&config), TAG, "radio");
    radio_on = true;
    // Passwords are only kept in our own store
    ESP_RETURN_ON_ERROR(esp_wifi_set_storage(WIFI_STORAGE_RAM), TAG, "storage");
    ESP_RETURN_ON_ERROR(esp_wifi_set_mode(WIFI_MODE_STA), TAG, "mode");
    return esp_wifi_start();
}

static bool join(const network_t *network)
{
    wifi_config_t config = {0};
    memcpy(config.sta.ssid, network->name, strlen(network->name));
    memcpy(config.sta.password, network->password, strlen(network->password));
    if (esp_wifi_set_config(WIFI_IF_STA, &config) != ESP_OK) {
        return false;
    }
    // One more attempt, because the first one after switching on sometimes fails
    for (int attempt = 0; attempt < 2; attempt++) {
        xEventGroupClearBits(events, GOT_IP | LOST);
        if (esp_wifi_connect() != ESP_OK) {
            return false;
        }
        EventBits_t bits = xEventGroupWaitBits(events, GOT_IP | LOST, pdFALSE, pdFALSE, pdMS_TO_TICKS(TIMEOUT_MS));
        if (bits & GOT_IP) {
            return true;
        }
        if (!(bits & LOST)) {
            esp_wifi_disconnect();
            xEventGroupWaitBits(events, LOST, pdFALSE, pdFALSE, pdMS_TO_TICKS(1000));
        }
    }
    return false;
}

box_wifi_result_t box_wifi_connect(void)
{
    if (events && (xEventGroupGetBits(events) & GOT_IP)) {
        return BOX_WIFI_CONNECTED;
    }
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    bool any = false;
    for (int i = 0; i < BOX_WIFI_MAX; i++) {
        any |= networks[i].name[0] != '\0';
    }
    if (!any) {
        return BOX_WIFI_NONE_SAVED;
    }

    if (start_radio() != ESP_OK || esp_wifi_scan_start(NULL, true) != ESP_OK) {
        return BOX_WIFI_FAILED;
    }
    box_wifi_result_t result = BOX_WIFI_NOT_IN_RANGE;
    wifi_ap_record_t found;
    while (esp_wifi_scan_get_ap_record(&found) == ESP_OK) { // strongest first
        ESP_LOGI(TAG, "in range: '%s', %d dBm, channel %d", (const char *)found.ssid, found.rssi, found.primary);
        int place = found.ssid[0] ? find(networks, (const char *)found.ssid) : -1;
        if (place < 0) {
            continue;
        }
        ESP_LOGI(TAG, "joining a saved network, signal %d dBm", found.rssi);
        if (join(&networks[place])) {
            result = BOX_WIFI_CONNECTED;
            break;
        }
        result = BOX_WIFI_FAILED;
        networks[place].name[0] = '\0'; // do not try its other access points as well
    }
    esp_wifi_clear_ap_list();
    return result;
}

void box_wifi_disconnect(void)
{
    if (radio_on) {
        esp_wifi_stop();
        esp_wifi_deinit(); // frees about 50 KB of internal RAM
        radio_on = false;
        xEventGroupClearBits(events, GOT_IP);
    }
}
