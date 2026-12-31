#include "net.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "box_system.h"
#include "esp_crt_bundle.h"
#include "esp_heap_caps.h"
#include "esp_http_client.h"
#include "esp_log.h"
#include "esp_mac.h"
#include "esp_random.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/task.h"
#include "system.h"
#include "timekeeper.h"
#include "zone.h"

#define JOBS       16
#define LINGER_S   15 // the radio stays on for this long after the last job
#define SERVERS    2     // the platform and the bucket: a new secure connection takes a second

static const char *TAG = "net";

// ---- Jobs ----

typedef struct {
    void (*run)(void *);
    void *arg;
} job_t;

static QueueHandle_t jobs;
static volatile int linger_s = LINGER_S;
static volatile bool cut_off;
static bool task_running; // protected by the LVGL lock

static void close_connections(void);

static void net_task(void *unused)
{
    for (;;) {
        job_t job;
        if (xQueueReceive(jobs, &job, pdMS_TO_TICKS(linger_s * 1000))) {
            job.run(job.arg);
            continue;
        }
        close_connections();
        box_wifi_disconnect();
        box_lock();
        task_running = uxQueueMessagesWaiting(jobs) > 0; // unless something came in meanwhile
        bool finished = !task_running;
        box_unlock();
        if (finished) {
            break;
        }
    }
    vTaskDelete(NULL);
}

static bool start(void (*run)(void *arg), void *arg, bool first)
{
    if (jobs == NULL) {
        jobs = xQueueCreate(JOBS, sizeof(job_t));
    }
    job_t job = {run, arg};
    if (!(first ? xQueueSendToFront(jobs, &job, 0) : xQueueSend(jobs, &job, 0))) {
        ESP_LOGE(TAG, "too many jobs, one is lost");
        return false;
    }
    if (!task_running) {
        task_running = xTaskCreate(net_task, "net", 10 * 1024, NULL, 3, NULL) == pdPASS;
    }
    return true;
}

bool net_start(void (*run)(void *arg), void *arg) { return start(run, arg, false); }
bool net_start_first(void (*run)(void *arg), void *arg) { return start(run, arg, true); }

bool net_is_cut_off(void) { return cut_off; }

void net_set_linger(int seconds) { linger_s = LV_MAX(seconds, LINGER_S); }

const char *net_join(void)
{
    box_wifi_result_t result = box_wifi_connect();
    if (result != BOX_WIFI_CONNECTED) {
        box_set_online(false);
        cut_off = true;
    }
    switch (result) {
    case BOX_WIFI_CONNECTED: return NULL;
    case BOX_WIFI_NONE_SAVED: return "No Wi-Fi network is saved.";
    case BOX_WIFI_NOT_IN_RANGE: return "No saved Wi-Fi network is in range.";
    case BOX_WIFI_WRONG_PASSWORD: return "The password of the Wi-Fi network has changed.";
    default: return "Could not join the Wi-Fi network.";
    }
}

// ---- Identity ----

void net_get_identity(char id[NET_ID_SIZE], char secret[NET_SECRET_SIZE])
{
    uint8_t mac[6];
    esp_read_mac(mac, ESP_MAC_EFUSE_FACTORY);
    snprintf(id, NET_ID_SIZE, "%02x%02x%02x%02x%02x%02x", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);

    box_lock();
    box_shared_get_text("device_secret", secret, NET_SECRET_SIZE, "");
    if (strlen(secret) != NET_SECRET_SIZE - 1) {
        // Jobs run with the radio on, and only then are the random numbers truly random
        uint8_t bytes[32];
        esp_fill_random(bytes, sizeof(bytes));
        for (int i = 0; i < 32; i++) {
            snprintf(secret + 2 * i, 3, "%02x", bytes[i]);
        }
        box_shared_set_text("device_secret", secret);
    }
    box_unlock();
}

// ---- Requests ----

typedef struct {
    esp_http_client_handle_t client;
    char server[64]; // scheme, host and port
    int64_t used;
} connection_t;

static connection_t connections[SERVERS];

static void close_connection(connection_t *connection)
{
    if (connection->client) {
        esp_http_client_cleanup(connection->client);
    }
    *connection = (connection_t){0};
}

static void close_connections(void)
{
    for (int i = 0; i < SERVERS; i++) {
        close_connection(&connections[i]);
    }
}

typedef struct {
    net_answer_t answer;
    size_t capacity;
    const net_request_t *request;
    bool failed;   // too large, or refused by the request's own receive()
    int64_t utc;   // when it was sent, from its "Date"
    bool streamed; // receive() has had some of it, so there is no second attempt
} receiving_t;

static esp_err_t on_event(esp_http_client_event_t *event)
{
    receiving_t *receiving = event->user_data;
    net_answer_t *answer = &receiving->answer;
    if (event->event_id == HTTP_EVENT_ON_HEADER && strcasecmp(event->header_key, "ETag") == 0) {
        strlcpy(answer->etag, event->header_value, sizeof(answer->etag));
    } else if (event->event_id == HTTP_EVENT_ON_HEADER && strcasecmp(event->header_key, "Date") == 0) {
        receiving->utc = zone_parse_date(event->header_value);
    } else if (event->event_id == HTTP_EVENT_ON_DATA && !receiving->failed && receiving->request->receive
               && esp_http_client_get_status_code(event->client) == 200) {
        receiving->streamed = true;
        answer->size += event->data_len;
        receiving->failed = !receiving->request->receive(receiving->request->arg, event->data, event->data_len);
    } else if (event->event_id == HTTP_EVENT_ON_DATA && !receiving->failed) {
        size_t needed = answer->size + event->data_len + 1;
        if (needed > receiving->capacity) {
            size_t capacity = needed < 4096 ? 4096 : needed * 2;
            char *grown = needed > NET_ANSWER_MAX ? NULL
                                                  : heap_caps_realloc(answer->data, capacity, MALLOC_CAP_SPIRAM);
            if (grown == NULL) {
                ESP_LOGE(TAG, "the answer is too large");
                receiving->failed = true;
                return ESP_OK;
            }
            answer->data = grown;
            receiving->capacity = capacity;
        }
        memcpy(answer->data + answer->size, event->data, event->data_len);
        answer->size += event->data_len;
        answer->data[answer->size] = '\0';
    }
    return ESP_OK;
}

static connection_t *connect_to(const char *url)
{
    const char *host = strstr(url, "://");
    size_t length = host ? (size_t)(host + 3 - url) + strcspn(host + 3, "/") : 0;
    if (length == 0 || length >= sizeof(connections[0].server)) {
        return NULL;
    }
    connection_t *connection = &connections[0];
    for (int i = 0; i < SERVERS; i++) {
        if (strlen(connections[i].server) == length && strncmp(connections[i].server, url, length) == 0) {
            return &connections[i];
        }
        if (connections[i].used < connection->used) {
            connection = &connections[i];
        }
    }
    close_connection(connection); // the one used longest ago
    esp_http_client_config_t config = {
        .url = url,
        .timeout_ms = 15000,
        .crt_bundle_attach = esp_crt_bundle_attach,
        .event_handler = on_event,
        .buffer_size = 4096,
        .buffer_size_tx = 4096, // for the access token
        .keep_alive_enable = true,
        .disable_auto_redirect = true,
    };
    connection->client = esp_http_client_init(&config);
    if (connection->client == NULL) {
        return NULL;
    }
    memcpy(connection->server, url, length);
    return connection;
}

static void set_header(esp_http_client_handle_t client, const char *name, const char *value)
{
    if (value) {
        esp_http_client_set_header(client, name, value);
    } else {
        esp_http_client_delete_header(client, name);
    }
}

static esp_err_t perform(connection_t *connection, const char *url, const net_request_t *request,
                         receiving_t *receiving)
{
    static char authorization[2048]; // only used by this task, and too large for its stack
    char id[NET_ID_SIZE], secret[NET_SECRET_SIZE], device[NET_ID_SIZE + NET_SECRET_SIZE], number[12];
    esp_http_client_handle_t client = connection->client;
    esp_http_client_set_url(client, url);
    esp_http_client_set_user_data(client, receiving);
    bool post = request->method && strcmp(request->method, "POST") == 0;
    esp_http_client_set_method(client, post              ? HTTP_METHOD_POST
                                       : request->method ? HTTP_METHOD_DELETE
                                                         : HTTP_METHOD_GET);
    esp_http_client_set_post_field(client, request->body, !request->body ? 0 : request->type ? request->body_size : strlen(request->body));
    set_header(client, "Content-Type", !request->body ? NULL : request->type ? request->type : "application/json");
    set_header(client, "If-None-Match", request->etag && request->etag[0] ? request->etag : NULL);
    if (request->as_device) {
        net_get_identity(id, secret);
        snprintf(device, sizeof(device), "%s:%s", id, secret);
    }
    set_header(client, "X-Mosaic-Device", request->as_device ? device : NULL);
    if (request->token) {
        snprintf(authorization, sizeof(authorization), "Bearer %s", request->token);
    }
    set_header(client, "Authorization", request->token ? authorization : NULL);
    set_header(client, "Baldosa-UI", "1.0");
    set_header(client, "Baldosa-Client", "mosaic/1.0.0");
    snprintf(number, sizeof(number), "%d", SYSTEM_API);
    set_header(client, "X-Mosaic-Api", number);
    snprintf(number, sizeof(number), "%d", BOX_API); // for apps in C
    set_header(client, "X-Mosaic-Box-Api", number);
    if (post) {
        char key[33];
        for (int i = 0; i < 4; i++) {
            snprintf(key + 8 * i, 9, "%08x", (unsigned)esp_random());
        }
        set_header(client, "Idempotency-Key", key);
    }
    return esp_http_client_perform(client);
}

net_answer_t net_request(const net_request_t *request)
{
    char url[256] = "";
    if (request->url[0] == '/') {
        box_lock();
        box_shared_get_text("platform", url, sizeof(url), "https://baldosa.app");
        box_unlock();
    }
    if (strlcat(url, request->url, sizeof(url)) >= sizeof(url)) {
        return (net_answer_t){0};
    }

    receiving_t receiving = {0};
    esp_err_t error = ESP_FAIL;
    // A server closes a connection that was idle, which only shows when it is used again
    for (int attempt = 0; attempt < 2 && error != ESP_OK && !receiving.streamed; attempt++) {
        connection_t *connection = connect_to(url);
        if (connection == NULL) {
            break;
        }
        bool reused = connection->used != 0;
        free(receiving.answer.data);
        receiving = (receiving_t){.request = request};
        error = perform(connection, url, request, &receiving);
        // The client gives up at a 401 that offers no way to sign in, before the body. It is an answer all the same
        bool refused = error != ESP_OK && esp_http_client_get_status_code(connection->client) == 401;
        error = refused ? ESP_OK : error;
        connection->used = esp_log_timestamp() + 1;
        receiving.answer.status = error == ESP_OK ? esp_http_client_get_status_code(connection->client) : 0;
        if (error != ESP_OK || refused) {
            close_connection(connection);
            if (!reused) {
                break;
            }
        }
    }
    if (error == ESP_OK || !receiving.failed) {
        box_set_online(error == ESP_OK);
    }
    if (request->url[0] == '/') { // the bucket may answer while the platform does not. 5xx is from the servers in front of it too
        cut_off = error != ESP_OK || receiving.answer.status >= 500;
    }
    if (receiving.utc && request->url[0] == '/' && !receiving.streamed) { // from the platform, and just now
        box_lock();
        timekeeper_take_utc(receiving.utc);
        box_unlock();
    }
    if (receiving.failed) {
        receiving.answer.status = 0;
    }
    if (receiving.answer.status == 0) {
        free(receiving.answer.data);
        receiving.answer.data = NULL;
        receiving.answer.size = 0;
    }
    ESP_LOGI(TAG, "%s: status %d, %u bytes", url, receiving.answer.status, (unsigned)receiving.answer.size);
    return receiving.answer;
}
