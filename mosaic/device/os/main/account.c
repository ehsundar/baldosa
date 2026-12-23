// Settings, Account: pairs the device with a person through mosaic's server (mosaic/docs/pairing.md).
// The requests happen in a task of their own, which lives while the page is open.
#include "account.h"

#include <stdio.h>
#include <string.h>
#include "box_system.h"
#include "cJSON.h"
#include "esp_app_desc.h"
#include "esp_crt_bundle.h"
#include "esp_http_client.h"
#include "esp_log.h"
#include "esp_mac.h"
#include "esp_random.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "pages.h"

#define ANSWER_MAX  1024
#define SECRET_SIZE 65 // 32 random bytes in hexadecimal
#define DIGITS      6

static const char *TAG = "account";

typedef enum { NOTHING, REGISTER, PAIR, RELEASE } job_t;

// All of these are protected by the LVGL lock
static lv_obj_t *content; // valid while the page exists
static bool task_running;
static job_t job;
static char digits[DIGITS + 1];
static char problem[128]; // shown with a button to try again
static char code[16];     // empty until the server has answered
static char owner[ACCOUNT_OWNER_SIZE];

static void refresh(void);

// ---- Requests ----

typedef struct {
    int status; // 0 if the server could not be reached
    cJSON *json;
} answer_t;

static const char *text_of(const cJSON *json, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, key));
    return text ? text : "";
}

static void get_hardware_id(char id[13])
{
    uint8_t mac[6];
    esp_read_mac(mac, ESP_MAC_EFUSE_FACTORY);
    snprintf(id, 13, "%02x%02x%02x%02x%02x%02x", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
}

// Made once. Call while the radio is on: only then are the random numbers truly random.
static void get_secret(char secret[SECRET_SIZE])
{
    box_lock();
    box_shared_get_text("device_secret", secret, SECRET_SIZE, "");
    if (strlen(secret) != SECRET_SIZE - 1) {
        uint8_t bytes[32];
        esp_fill_random(bytes, sizeof(bytes));
        for (int i = 0; i < 32; i++) {
            snprintf(secret + 2 * i, 3, "%02x", bytes[i]);
        }
        box_shared_set_text("device_secret", secret);
    }
    box_unlock();
}

// `body` may be NULL. Free the answer's json.
static answer_t request(esp_http_client_method_t method, const char *path, const char *body)
{
    char base[160], url[256], id[13], secret[SECRET_SIZE], device[sizeof(id) + sizeof(secret)];
    box_lock();
    box_shared_get_text("platform", base, sizeof(base), "https://ehsandar.dev");
    box_unlock();
    snprintf(url, sizeof(url), "%s/mosaic/api/v1/%s", base, path);
    get_hardware_id(id);
    get_secret(secret);
    snprintf(device, sizeof(device), "%s:%s", id, secret);

    answer_t answer = {0};
    esp_http_client_config_t config = {
        .url = url, .method = method, .timeout_ms = 15000, .crt_bundle_attach = esp_crt_bundle_attach,
    };
    esp_http_client_handle_t client = esp_http_client_init(&config);
    if (client == NULL) {
        return answer;
    }
    esp_http_client_set_header(client, "X-Mosaic-Device", device);
    esp_http_client_set_header(client, "Content-Type", "application/json");
    int length = body ? strlen(body) : 0;
    if (esp_http_client_open(client, length) == ESP_OK && esp_http_client_write(client, body, length) == length
        && esp_http_client_fetch_headers(client) >= 0) {
        char text[ANSWER_MAX];
        int size = esp_http_client_read_response(client, text, sizeof(text));
        answer.status = esp_http_client_get_status_code(client);
        answer.json = size > 0 ? cJSON_ParseWithLength(text, size) : NULL;
    }
    esp_http_client_cleanup(client);
    ESP_LOGI(TAG, "%s: status %d", path, answer.status);
    return answer;
}

// ---- Work in the background ----

static void set_owner(const char *name)
{
    strlcpy(owner, name, sizeof(owner));
    box_shared_set_text("owner", owner);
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

static answer_t perform(job_t what, const char *entered)
{
    char body[256];
    if (what == PAIR) {
        snprintf(body, sizeof(body), "{\"digits\":\"%s\"}", entered);
        return request(HTTP_METHOD_POST, "device/pairing", body);
    }
    if (what == RELEASE) {
        return request(HTTP_METHOD_DELETE, "device/pairing", NULL);
    }
    char id[13], secret[SECRET_SIZE];
    get_hardware_id(id);
    get_secret(secret);
    snprintf(body, sizeof(body), "{\"hardware_id\":\"%s\",\"secret\":\"%s\",\"firmware\":\"%.32s\"}", id, secret,
             esp_app_get_description()->version);
    return request(HTTP_METHOD_POST, "devices", body);
}

static void work(job_t what, const char *entered)
{
    const char *no_wifi = join_wifi();
    answer_t answer = no_wifi ? (answer_t){0} : perform(what, entered);
    const cJSON *error = cJSON_GetObjectItemCaseSensitive(answer.json, "error");

    box_lock();
    problem[0] = '\0';
    if (answer.status == 200 && text_of(answer.json, "code")[0]) {
        strlcpy(code, text_of(answer.json, "code"), sizeof(code));
        set_owner(text_of(answer.json, "owner"));
    } else if (answer.status == 204) {
        set_owner("");
    } else if (what == PAIR && error) {
        ui_alert("Not paired", text_of(error, "message"));
    } else {
        const char *message = text_of(error, "message");
        strlcpy(problem, no_wifi ? no_wifi : message[0] ? message : "The server cannot be reached.", sizeof(problem));
    }
    refresh();
    settings_page_refresh();
    box_unlock();
    cJSON_Delete(answer.json);
}

static void account_task(void *unused)
{
    for (;;) {
        char entered[sizeof(digits)];
        box_lock();
        job_t next = job;
        job = NOTHING;
        strlcpy(entered, digits, sizeof(entered));
        bool open = content != NULL;
        box_unlock();

        if (next != NOTHING) {
            work(next, entered);
        } else if (open) {
            vTaskDelay(pdMS_TO_TICKS(100));
        } else {
            box_wifi_disconnect();
            box_lock();
            bool finished = content == NULL && job == NOTHING; // unless the user came back meanwhile
            task_running = !finished;
            box_unlock();
            if (finished) {
                break;
            }
        }
    }
    vTaskDelete(NULL);
}

static void start(job_t next)
{
    job = next;
    if (!task_running) {
        task_running = xTaskCreate(account_task, "account", 8 * 1024, NULL, 3, NULL) == pdPASS;
    }
}

// ---- Pages ----

static lv_obj_t *add_text(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *text)
{
    lv_obj_t *label = ui_text(parent, font, color, text);
    lv_obj_set_width(label, lv_pct(100));
    lv_obj_set_style_text_align(label, LV_TEXT_ALIGN_CENTER, 0);
    return label;
}

static void on_wheel(int value, void *place)
{
    digits[(intptr_t)place] = '0' + value;
}

static void on_pair(lv_event_t *event)
{
    ui_nav_pop();
    start(PAIR);
}

static void on_enter(lv_event_t *event)
{
    lv_obj_t *page = ui_page_push("Enter code");
    lv_obj_set_scrollable(page, false);
    lv_obj_t *wheels = ui_box(page);
    lv_obj_set_width(wheels, lv_pct(100));
    lv_obj_set_flex_flow(wheels, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(wheels, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    strcpy(digits, "000000");
    for (intptr_t i = 0; i < DIGITS; i++) {
        lv_obj_t *wheel = ui_wheel(wheels, 0, 9, 1, 0, "%d", on_wheel, (void *)i);
        lv_obj_set_style_pad_hor(wheel, 0, 0);
        lv_obj_set_width(wheel, 66);
        lv_roller_set_visible_row_count(wheel, 3);
        if (i == DIGITS / 2) {
            lv_obj_set_style_margin_left(wheel, UI_GAP, 0); // in two groups, as on the website
        }
    }
    lv_obj_set_width(ui_button(page, "Pair", UI_BLUE, UI_TEXT, on_pair, NULL), lv_pct(100));
}

static void on_retry(lv_event_t *event)
{
    problem[0] = '\0';
    start(REGISTER);
    // The task redraws the page. Doing it here would delete the button during its own event.
    ui_set_enabled(lv_event_get_target_obj(event), false);
}

static void release(void *unused)
{
    start(RELEASE);
}

static void on_release(lv_event_t *event)
{
    ui_confirm("Remove account?", "This mosaic is signed out. Anyone who has it can then pair it.", "Remove", release,
               NULL);
}

static void on_deleted(lv_event_t *event)
{
    content = NULL;
}

static void refresh(void)
{
    if (content == NULL) {
        return;
    }
    lv_obj_clean(content);
    if (problem[0]) {
        lv_obj_set_style_pad_top(add_text(content, &ui_font_body, UI_TEXT_2, problem), 60, 0);
        lv_obj_set_width(ui_button(content, "Try again", UI_SURFACE_2, UI_TEXT, on_retry, NULL), lv_pct(100));
    } else if (code[0] == '\0') {
        lv_obj_set_style_pad_top(add_text(content, &ui_font_body, UI_TEXT_2, "Connecting"), 80, 0);
    } else if (owner[0]) {
        lv_obj_t *group = ui_group(content, NULL);
        ui_row(group, "Paired with", owner, NULL, NULL);
        ui_row(group, "Code", code, NULL, NULL);
        ui_row_action(ui_group(content, NULL), "Remove account", UI_RED, on_release, NULL);
    } else {
        add_text(content, &ui_font_title, UI_TEXT, code);
        add_text(content, &ui_font_caption, UI_TEXT_2,
                 "Add this code at\nehsandar.dev/mosaic\nthen enter the six digits from there.");
        lv_obj_set_width(ui_button(content, "Enter code", UI_BLUE, UI_TEXT, on_enter, NULL), lv_pct(100));
    }
}

void account_get_owner(char name[ACCOUNT_OWNER_SIZE])
{
    box_shared_get_text("owner", name, ACCOUNT_OWNER_SIZE, "");
}

void account_page_open(void)
{
    content = ui_page_push("Account");
    lv_obj_add_event_cb(content, on_deleted, LV_EVENT_DELETE, NULL);
    code[0] = problem[0] = '\0'; // ask again every time, because the website may have changed it
    start(REGISTER);
    refresh();
}
