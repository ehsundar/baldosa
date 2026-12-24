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
#define REFUSED_MS (10 * 60 * 1000)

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

bool box_wifi_is_saved(const char *name)
{
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    return name[0] && find(networks, name) >= 0;
}

bool box_wifi_is_full(void)
{
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    return find(networks, "") < 0;
}

// ---- Connection ----

static EventGroupHandle_t events;
static bool radio_on;
static char joining[BOX_WIFI_NAME_SIZE]; // the last one tried
static volatile int reason;              // why it was lost
static struct {
    char name[BOX_WIFI_NAME_SIZE];
    uint32_t at;
} refused; // the last one whose saved password was wrong

// Trying again and again would keep the network task busy for 10 s each time. After a while it may have been a bad signal.
static bool is_refused(const char *name)
{
    return refused.name[0] && strcmp(refused.name, name) == 0 && esp_log_timestamp() - refused.at < REFUSED_MS;
}

bool box_wifi_is_refused(const char *name) { return is_refused(name); }

static void remember_refused(const char *name)
{
    strlcpy(refused.name, name, sizeof(refused.name));
    refused.at = esp_log_timestamp();
}

static void on_event(void *unused, esp_event_base_t base, int32_t id, void *data)
{
    if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        xEventGroupClearBits(events, LOST);
        xEventGroupSetBits(events, GOT_IP);
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        reason = ((wifi_event_sta_disconnected_t *)data)->reason;
        ESP_LOGI(TAG, "disconnected, reason %d", reason);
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

static bool is_connected(void) { return events && (xEventGroupGetBits(events) & GOT_IP); }

static box_wifi_result_t join(const network_t *network)
{
    wifi_config_t config = {.sta = {
        .scan_method = WIFI_ALL_CHANNEL_SCAN, // the strongest of several with this name
        .sort_method = WIFI_CONNECT_AP_BY_SIGNAL,
        .sae_pwe_h2e = WPA3_SAE_PWE_BOTH,
    }};
    memcpy(config.sta.ssid, network->name, strnlen(network->name, sizeof(config.sta.ssid)));
    memcpy(config.sta.password, network->password, strnlen(network->password, sizeof(config.sta.password)));
    strlcpy(joining, network->name, sizeof(joining));
    if (is_connected()) {
        esp_wifi_disconnect();
        xEventGroupWaitBits(events, LOST, pdFALSE, pdFALSE, pdMS_TO_TICKS(1000));
    }
    if (esp_wifi_set_config(WIFI_IF_STA, &config) != ESP_OK) {
        return BOX_WIFI_FAILED;
    }
    // One more attempt, because the first one after switching on sometimes fails
    reason = 0;
    for (int attempt = 0; attempt < 2; attempt++) {
        xEventGroupClearBits(events, GOT_IP | LOST);
        if (esp_wifi_connect() != ESP_OK) {
            return BOX_WIFI_FAILED;
        }
        EventBits_t bits = xEventGroupWaitBits(events, GOT_IP | LOST, pdFALSE, pdFALSE, pdMS_TO_TICKS(TIMEOUT_MS));
        if (bits & GOT_IP) {
            refused.name[0] = '\0';
            return BOX_WIFI_CONNECTED;
        }
        if (!(bits & LOST)) {
            esp_wifi_disconnect();
            xEventGroupWaitBits(events, LOST, pdFALSE, pdFALSE, pdMS_TO_TICKS(1000));
            reason = 0; // it let us in, but gave no address
        }
    }
    switch (reason) {
    case WIFI_REASON_AUTH_FAIL:
    case WIFI_REASON_4WAY_HANDSHAKE_TIMEOUT:
    case WIFI_REASON_HANDSHAKE_TIMEOUT:
    case WIFI_REASON_MIC_FAILURE: return BOX_WIFI_WRONG_PASSWORD;
    case WIFI_REASON_NO_AP_FOUND: return BOX_WIFI_NOT_IN_RANGE;
    default: return BOX_WIFI_FAILED;
    }
}

box_wifi_result_t box_wifi_join(const char *name, const char *password)
{
    network_t network = {0};
    if (password) {
        strlcpy(network.name, name, sizeof(network.name));
        strlcpy(network.password, password, sizeof(network.password));
    } else {
        network_t networks[BOX_WIFI_MAX];
        load(networks);
        int place = find(networks, name);
        if (place < 0) {
            return BOX_WIFI_NONE_SAVED;
        }
        network = networks[place];
    }
    box_wifi_result_t result = start_radio() == ESP_OK ? join(&network) : BOX_WIFI_FAILED;
    if (result == BOX_WIFI_WRONG_PASSWORD && password == NULL) {
        remember_refused(name);
    }
    return result;
}

bool box_wifi_get_current(char name[BOX_WIFI_NAME_SIZE])
{
    bool connected = is_connected();
    strlcpy(name, connected ? joining : "", BOX_WIFI_NAME_SIZE);
    return connected;
}

int box_wifi_scan(box_wifi_found_t *found, int max)
{
    int count = 0;
    if (start_radio() != ESP_OK || esp_wifi_scan_start(NULL, true) != ESP_OK) {
        return 0;
    }
    wifi_ap_record_t record;
    while (count < max && esp_wifi_scan_get_ap_record(&record) == ESP_OK) { // strongest first
        const char *name = (const char *)record.ssid;
        bool known = name[0] == '\0'; // it hides its name
        for (int i = 0; i < count; i++) {
            known |= strcmp(found[i].name, name) == 0;
        }
        if (!known) {
            wifi_auth_mode_t mode = record.authmode;
            found[count] = (box_wifi_found_t){
                .signal = record.rssi,
                .open = mode == WIFI_AUTH_OPEN || mode == WIFI_AUTH_OWE,
                .company = mode == WIFI_AUTH_WPA2_ENTERPRISE || mode == WIFI_AUTH_WPA3_ENTERPRISE
                           || mode == WIFI_AUTH_WPA2_WPA3_ENTERPRISE || mode == WIFI_AUTH_WPA_ENTERPRISE,
            };
            strlcpy(found[count++].name, name, BOX_WIFI_NAME_SIZE);
        }
    }
    esp_wifi_clear_ap_list();
    return count;
}

box_wifi_result_t box_wifi_connect(void)
{
    if (is_connected()) {
        return BOX_WIFI_CONNECTED;
    }
    network_t networks[BOX_WIFI_MAX];
    load(networks);
    bool any = false, any_good = false;
    for (int i = 0; i < BOX_WIFI_MAX; i++) {
        bool bad = is_refused(networks[i].name);
        any |= networks[i].name[0] != '\0';
        networks[i].name[0] = bad ? '\0' : networks[i].name[0];
        any_good |= networks[i].name[0] != '\0';
    }
    if (!any_good) {
        return any ? BOX_WIFI_WRONG_PASSWORD : BOX_WIFI_NONE_SAVED;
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
        result = join(&networks[place]);
        if (result == BOX_WIFI_CONNECTED) {
            break;
        }
        if (result == BOX_WIFI_WRONG_PASSWORD) {
            remember_refused(networks[place].name);
        }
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
