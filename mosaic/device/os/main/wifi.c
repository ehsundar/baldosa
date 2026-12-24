#include "wifi.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "boot.h"
#include "box_system.h"
#include "net.h"
#include "notify.h"
#include "runtime.h"

#define FOUND_MAX    16
#define WEAK_DBM     -75
#define PASSWORD_MIN 8 // of WPA
#define INTERNET_MS  15000 // until then, it may only be slow

typedef struct {
    char name[BOX_WIFI_NAME_SIZE];
    char password[BOX_WIFI_PASSWORD_SIZE];
    bool saved; // use the saved password
} job_t;

static box_wifi_found_t found[FOUND_MAX];
static int count;
static bool searching;
static char joining[BOX_WIFI_NAME_SIZE]; // or empty
static char problem[96];
static uint32_t joined_at;
static lv_obj_t *entry;                  // the page for the password, while it is open
static char asked[BOX_WIFI_NAME_SIZE];   // whose password that is

// ---- Searching ----

static void scan_job(void *unused)
{
    static box_wifi_found_t now[FOUND_MAX]; // only this task uses it
    int number = box_wifi_scan(now, FOUND_MAX);
    box_lock();
    memcpy(found, now, sizeof(found));
    count = number;
    searching = false;
    runtime_refresh();
    box_unlock();
    if (net_join() == NULL) { // whoever looks at networks wants to be connected
        box_lock();
        joined_at = lv_tick_get();
        runtime_refresh();
        box_unlock();
    }
}

void wifi_scan(void)
{
    if (!searching) {
        searching = net_start_first(scan_job, NULL);
        runtime_refresh();
    }
}

// ---- Joining ----

static void ask_password(const char *name);

static void take_result(const job_t *job, box_wifi_result_t result)
{
    joining[0] = '\0';
    if (entry) {
        ui_entry_set_busy(entry, NULL);
    }
    if (result == BOX_WIFI_CONNECTED) {
        if (!job->saved) {
            box_wifi_save(job->name, job->password);
        }
        joined_at = lv_tick_get();
        if (entry) {
            ui_nav_pop();
        }
        boot_start();   // if this is the first network since the start
        notify_check(); // also tells whether there is internet behind it
    } else if (result == BOX_WIFI_WRONG_PASSWORD && job->saved) {
        ask_password(job->name); // it was changed
    } else {
        const char *text = result == BOX_WIFI_WRONG_PASSWORD ? "The password is not right."
                           : result == BOX_WIFI_NOT_IN_RANGE ? "The network is not there any more."
                                                             : "The network did not answer. Go closer, or try again.";
        strlcpy(problem, text, sizeof(problem));
        if (entry) { // the text stays there, to be corrected
            ui_alert("Not connected", text);
        }
    }
    runtime_refresh();
}

static void join_job(void *arg)
{
    job_t *job = arg;
    box_wifi_result_t result = box_wifi_join(job->name, job->saved ? NULL : job->password);
    box_lock();
    take_result(job, result);
    box_unlock();
    if (result != BOX_WIFI_CONNECTED) {
        net_join(); // back to one that works
    }
    memset(job, 0, sizeof(*job));
    free(job);
}

static void start(const char *name, const char *password)
{
    job_t *job = calloc(1, sizeof(*job));
    if (job == NULL || joining[0]) {
        free(job);
        return;
    }
    strlcpy(job->name, name, sizeof(job->name));
    strlcpy(job->password, password ? password : "", sizeof(job->password));
    job->saved = password == NULL;
    problem[0] = '\0';
    if (net_start_first(join_job, job)) {
        strlcpy(joining, name, sizeof(joining));
    } else {
        free(job);
    }
    runtime_refresh();
}

static void on_password(const char *password, void *unused)
{
    start(asked, password);
    if (joining[0]) {
        ui_entry_set_busy(entry, "Connecting");
    }
}

static void on_entry_deleted(lv_event_t *event) { entry = NULL; }

static void ask_password(const char *name)
{
    strlcpy(asked, name, sizeof(asked));
    entry = ui_entry_push(name, "Password", "Join", PASSWORD_MIN, BOX_WIFI_PASSWORD_SIZE - 1, on_password, NULL);
    lv_obj_add_event_cb(entry, on_entry_deleted, LV_EVENT_DELETE, NULL);
}

const char *wifi_join(const char *name)
{
    char current[BOX_WIFI_NAME_SIZE];
    if (joining[0] || entry || (box_wifi_get_current(current) && strcmp(current, name) == 0)) {
        return NULL;
    }
    const box_wifi_found_t *network = NULL;
    for (int i = 0; i < count; i++) {
        network = strcmp(found[i].name, name) == 0 ? &found[i] : network;
    }
    if (network == NULL) {
        return "This network is not there any more.";
    }
    problem[0] = '\0';
    if (box_wifi_is_refused(name)) {
        ask_password(name);
    } else if (box_wifi_is_saved(name)) {
        start(name, NULL);
    } else if (box_wifi_is_full()) {
        return "Six networks are saved already. Forget one of them first.";
    } else if (network->company) {
        return "This network asks for a user name. The device can only join networks with a password.";
    } else if (network->open) {
        start(name, "");
    } else {
        ask_password(name);
    }
    return NULL;
}

// ---- For the screens ----

bool wifi_is_set_up(void)
{
    char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE];
    return box_wifi_names(names) > 0;
}

static void add_found(cJSON *nearby, const box_wifi_found_t *network, bool is_current)
{
    const char *state = is_current                             ? "Connected"
                        : strcmp(joining, network->name) == 0 ? "Connecting"
                        : box_wifi_is_refused(network->name)   ? "Password changed"
                        : box_wifi_is_saved(network->name)     ? "Saved"
                        : network->open                        ? "No password"
                                                               : "";
    bool weak = network->signal < WEAK_DBM;
    char detail[40];
    snprintf(detail, sizeof(detail), "%s%s%s", state, state[0] && weak ? ", " : "", !weak ? "" : state[0] ? "weak signal" : "Weak signal");
    cJSON *item = cJSON_CreateObject();
    cJSON_AddStringToObject(item, "name", network->name);
    cJSON_AddStringToObject(item, "detail", detail);
    cJSON_AddItemToArray(nearby, item);
}

cJSON *wifi_describe(void)
{
    char current[BOX_WIFI_NAME_SIZE], names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE];
    bool connected = box_wifi_get_current(current);
    int saved = box_wifi_names(names), refused = 0;
    for (int i = 0; i < saved; i++) {
        refused += box_wifi_is_refused(names[i]);
    }
    cJSON *wifi = cJSON_CreateObject();
    cJSON_AddStringToObject(wifi, "current", current);
    cJSON_AddStringToObject(wifi, "state", connected          ? current
                                           : saved == 0       ? "Not connected"
                                           : refused == saved ? "Password changed"
                                                              : "Connects when needed");
    cJSON_AddStringToObject(wifi, "joining", joining);
    cJSON_AddBoolToObject(wifi, "searching", searching);
    cJSON_AddBoolToObject(wifi, "no_internet", connected && !box_is_online() && lv_tick_elaps(joined_at) > INTERNET_MS);
    cJSON_AddStringToObject(wifi, "problem", problem);
    cJSON *nearby = cJSON_AddArrayToObject(wifi, "nearby");
    for (int first = 1; first >= 0; first--) { // the present one on top
        for (int i = 0; i < count; i++) {
            bool is_current = connected && strcmp(found[i].name, current) == 0;
            if (is_current == first) {
                add_found(nearby, &found[i], is_current);
            }
        }
    }
    cJSON *networks = cJSON_AddArrayToObject(wifi, "networks");
    for (int i = 0; i < saved; i++) {
        cJSON *network = cJSON_CreateObject();
        cJSON_AddStringToObject(network, "name", names[i]);
        cJSON_AddItemToArray(networks, network);
    }
    return wifi;
}
