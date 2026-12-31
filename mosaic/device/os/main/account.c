#include "account.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "box_system.h"
#include "cJSON.h"
#include "esp_app_desc.h"
#include "esp_log.h"
#include "net.h"
#include "runtime.h"
#include "sync.h"
#include "timekeeper.h"

#define DIGITS 6

// All of these are protected by the LVGL lock
static char owner[ACCOUNT_OWNER_SIZE];
static bool owner_known; // `owner` was read from the storage
static char code[16];
static char problem[128];
static int busy; // requests under way

static char token[1800]; // only for the network task
static volatile uint32_t good_until;

const char *account_owner(void)
{
    if (!owner_known) {
        box_shared_get_text("owner", owner, sizeof(owner), "");
        owner_known = true;
    }
    return owner;
}

const char *account_code(void) { return code; }
const char *account_problem(void) { return problem; }
bool account_is_busy(void) { return busy > 0; }

static void set_owner(const char *name)
{
    if (strcmp(account_owner(), name) != 0) {
        strlcpy(owner, name, sizeof(owner));
        box_shared_set_text("owner", owner);
        good_until = 0; // the token is the last one's
    }
}

void account_lost(void)
{
    box_lock();
    set_owner("");
    runtime_refresh();
    box_unlock();
}

// ---- Requests, in the network task ----

static const char *text_of(const cJSON *json, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, key));
    return text ? text : "";
}

// Remembers what the server says about this device, or what went wrong. `alert` shows a refusal at once.
static bool take_answer(net_answer_t answer, bool alert)
{
    cJSON *json = answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    const cJSON *error = cJSON_GetObjectItemCaseSensitive(json, "error");
    bool good = answer.status == 204 || (answer.status == 200 && text_of(json, "code")[0]);
    box_lock();
    problem[0] = '\0';
    if (answer.status == 204) {
        set_owner("");
    } else if (good) {
        strlcpy(code, text_of(json, "code"), sizeof(code));
        set_owner(text_of(json, "owner"));
        timekeeper_take_country(text_of(json, "country"));
        if (text_of(json, "firmware")[0]) {
            box_shared_set_text("firmware", text_of(json, "firmware"));
        }
        if (text_of(json, "packages")[0]) {
            box_shared_set_text("packages", text_of(json, "packages"));
        }
    } else if (alert && error) {
        ui_alert("Not paired", text_of(error, "message"));
    } else {
        const char *message = text_of(error, "message");
        strlcpy(problem, message[0] ? message : "The server cannot be reached.", sizeof(problem));
    }
    runtime_refresh();
    box_unlock();
    cJSON_Delete(json);
    free(answer.data);
    return good;
}

bool account_register(void)
{
    char id[NET_ID_SIZE], secret[NET_SECRET_SIZE], body[256];
    net_get_identity(id, secret);
    snprintf(body, sizeof(body), "{\"hardware_id\":\"%s\",\"secret\":\"%s\",\"firmware\":\"%.32s\"}", id, secret,
             esp_app_get_description()->version);
    return take_answer(net_request(&(net_request_t){.method = "POST", .url = "/mosaic/api/v1/devices", .body = body}),
                       false);
}

typedef enum { REFRESH, PAIR, RELEASE } what_t;

typedef struct {
    what_t what;
    char digits[DIGITS + 1];
} job_t;

static void run(void *arg)
{
    job_t *job = arg;
    const char *no_network = net_join();
    if (no_network) {
        box_lock();
        strlcpy(problem, no_network, sizeof(problem));
        box_unlock();
    } else if (job->what == REFRESH) {
        account_register();
    } else if (job->what == PAIR) {
        char body[32];
        snprintf(body, sizeof(body), "{\"digits\":\"%s\"}", job->digits);
        net_request_t request = {
            .method = "POST", .url = "/mosaic/api/v1/device/pairing", .body = body, .as_device = true,
        };
        if (take_answer(net_request(&request), true)) {
            sync_run(); // this person's apps
        }
    } else {
        take_answer(net_request(&(net_request_t){
                        .method = "DELETE", .url = "/mosaic/api/v1/device/pairing", .as_device = true}),
                    false);
    }
    box_lock();
    busy--;
    runtime_refresh();
    box_unlock();
    free(job);
}

static void start(what_t what, const char *digits)
{
    job_t *job = calloc(1, sizeof(*job));
    if (job) {
        job->what = what;
        strlcpy(job->digits, digits, sizeof(job->digits));
        busy++;
        problem[0] = '\0';
        net_start(run, job);
        runtime_refresh();
    }
}

void account_refresh(void) { start(REFRESH, ""); }
void account_release(void) { start(RELEASE, ""); }


void account_moved(void)
{
    good_until = 0;
    box_shared_set_text("packages", "");
    box_shared_set_text("firmware", "");
}

void account_drop_token(void) { good_until = 0; }

const char *account_token(void)
{
    if (token[0] && esp_log_timestamp() < good_until) {
        return token;
    }
    token[0] = '\0';
    net_answer_t answer = net_request(
        &(net_request_t){.method = "POST", .url = "/mosaic/api/v1/device/token", .as_device = true});
    cJSON *json = answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    const cJSON *seconds = cJSON_GetObjectItemCaseSensitive(json, "expires_in");
    if (answer.status == 200 && strlcpy(token, text_of(json, "access_token"), sizeof(token)) < sizeof(token)) {
        int valid = cJSON_IsNumber(seconds) ? seconds->valueint : 0;
        good_until = esp_log_timestamp() + (valid > 60 ? valid - 60 : 0) * 1000;
    } else {
        token[0] = '\0';
        if (answer.status == 409) {
            account_lost();
        }
    }
    cJSON_Delete(json);
    free(answer.data);
    return token[0] ? token : NULL;
}

// ---- The six digits: a page of the system, because no app should see them ----

static char entered[DIGITS + 1];

static void on_wheel(int value, void *place)
{
    entered[(intptr_t)place] = '0' + value;
}

static void on_pair(lv_event_t *event)
{
    ui_nav_pop();
    start(PAIR, entered);
}

void account_enter_code(void)
{
    lv_obj_t *page = ui_page_push("Enter code");
    lv_obj_set_scrollable(page, false);
    lv_obj_t *wheels = ui_box(page);
    lv_obj_set_width(wheels, lv_pct(100));
    lv_obj_set_flex_flow(wheels, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(wheels, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    strcpy(entered, "000000");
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
