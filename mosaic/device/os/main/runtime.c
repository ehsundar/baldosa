#include "runtime.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include "account.h"
#include "apps.h"
#include "box_system.h"
#include "bui.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "loader.h"
#include "net.h"
#include "packages.h"
#include "sync.h"
#include "system.h"
#include "template.h"
#include "tile.h"
#include "wifi.h"

#define TICK_MS    250
#define LIVE_MS    50 // for $live
#define ROUTE_SIZE 128
#define MAX_PAGES  9 // the UI kit has room for 12, with the launcher and the system's own pages
#define ICONS_MAX  24 // pictures loaded for one screen
#define MAX_NESTED 4  // actions of an app that run each other
#define SCROLL     240
#define BOOT_MS    15000 // how long the first screen of an app waits for its `boot.sync`

static const char *TAG = "runtime";

typedef struct page {
    struct page *next;
    app_t *app;
    unsigned serial; // jobs know the page by this, because it may be gone when they are done
    char route[ROUTE_SIZE];
    lv_obj_t *content;
    bui_view_t *view;
    const cJSON *screen; // in the package. NULL if it comes from the app's server
    cJSON *params;       // of the route
    char *shown;         // the document on the screen as text, to see if anything has changed
    cJSON *refresh;      // `refresh` of the document on the screen
    cJSON *received;     // from the server, not drawn yet
    bool visible, loading, stale;
    bool held;  // until the app's `boot.sync` is through
    bool noted; // the problem with that is shown
} page_t;

static page_t *pages;
static unsigned last_serial;
static app_t *booting; // whose boot steps are being run right now, by the code that is running
static app_t *launcher, *current; // `current` is NULL while the launcher or a module is in front
static unsigned current_serial;   // counts the apps that were opened
static bool launcher_changed, dirty;
static int waiting;

// What to open
typedef struct {
    char id[16], route[ROUTE_SIZE];
} target_t;
static target_t after_pairing; // once the device has an owner

static void open_page(app_t *app, const char *route);
static void boot(app_t *app);
static void boot_again(app_t *app);
static void run_action(app_t *app, page_t *page, const cJSON *action, const cJSON *values, int nested);

// ---- Reading JSON ----

static const cJSON *get(const cJSON *node, const char *key)
{
    return cJSON_GetObjectItemCaseSensitive(node, key);
}

static const char *text_of(const cJSON *node, const char *key)
{
    const char *text = cJSON_GetStringValue(get(node, key));
    return text ? text : "";
}

static bool is(const cJSON *node, const char *key, const char *value)
{
    return strcmp(text_of(node, key), value) == 0;
}

// ---- Apps ----

static app_t *load_app(const package_t *package)
{
    app_t *app = calloc(1, sizeof(*app));
    LV_ASSERT_MALLOC(app);
    strlcpy(app->id, package->id, sizeof(app->id));
    strlcpy(app->name, package->name, sizeof(app->name));
    app->version = package->version;
    app->system = package->system;
    app->package = cJSON_Duplicate(package->json, true);
    app->data = system_load(package->id);
    app->boot.serial = ++last_serial;
    app->boot.started = lv_tick_get();
    return app;
}

static void free_app(app_t *app)
{
    cJSON_Delete(app->package);
    cJSON_Delete(app->data);
    free(app);
}

// Without `current`, the launcher is in front. Its crash is worth knowing too, if it is a downloaded one.
static void close_current(void)
{
    if (current) {
        if (current->code) {
            loader_close();
        } else {
            box_app_end();
        }
        free_app(current);
        current = NULL;
        after_pairing.id[0] = '\0';
    }
    box_home_show_bar(false);
    loader_mark(launcher->id, launcher->name);
}

static void on_last_page_gone(void *serial)
{
    if (current && current_serial == (uintptr_t)serial) {
        close_current();
    }
}

void runtime_go_home(void)
{
    ui_nav_home(); // a module's code must still exist here, because it may handle LV_EVENT_DELETE
    loader_close();
    close_current();
}

static void open_app(const package_t *package, const char *route)
{
    runtime_go_home();
    current = load_app(package);
    current_serial++;
    box_app_begin(current->id);
    loader_mark(current->id, current->name);
    boot(current);
    open_page(current, route);
    box_home_show_bar(true);
}

// A native module shows its screens. Its code is loaded already, and stays until the last page is gone.
void box_screens_open(const box_screens_t *screens)
{
    cJSON *manifest = loader_take_manifest();
    if (current || manifest == NULL) {
        cJSON_Delete(manifest);
        return;
    }
    app_t *app = calloc(1, sizeof(*app));
    LV_ASSERT_MALLOC(app);
    strlcpy(app->id, text_of(manifest, "id"), sizeof(app->id));
    strlcpy(app->name, text_of(manifest, "name"), sizeof(app->name));
    app->version = get(manifest, "version")->valueint;
    app->package = manifest;
    app->data = system_load(app->id);
    app->code = screens;
    app->boot.serial = ++last_serial;
    app->boot.background = app->boot.done = true;
    current = app;
    current_serial++;
    open_page(app, "/");
}

void box_screens_refresh(void)
{
    dirty = true;
}

static void open_now(void *arg)
{
    target_t *target = arg;
    if (packages_find(target->id) == NULL && apps_find(target->id) == NULL) { // the store has its page
        snprintf(target->route, sizeof(target->route), "/apps/%s", target->id);
        strlcpy(target->id, "store", sizeof(target->id));
    }
    const char *id = target->id;
    const package_t *package = packages_find(id);
    if (strcmp(id, launcher->id) == 0) {
        runtime_go_home();
    } else if (package && is(package->json, "requires", "account") && !account_owner()[0]) {
        open_app(packages_find("settings"), "/account");
        after_pairing = *target;
    } else if (package) {
        open_app(package, target->route);
    } else {
        runtime_go_home();
        if (loader_open(id)) {
            box_home_show_bar(true);
        } else {
            loader_mark(launcher->id, launcher->name);
        }
    }
    free(target);
}

void runtime_open(const char *id)
{
    runtime_open_at(id, "/");
}

void runtime_open_at(const char *id, const char *route)
{
    target_t *target = calloc(1, sizeof(*target));
    if (target) {
        strlcpy(target->id, id, sizeof(target->id));
        strlcpy(target->route, route[0] == '/' ? route : "/", sizeof(target->route));
        lv_async_call(open_now, target);
    }
}

bool runtime_is_in_front(const app_t *app)
{
    return app == current;
}

void runtime_app_changed(const char *id)
{
    launcher_changed |= launcher && strcmp(id, launcher->id) == 0;
    dirty = true;
}

void runtime_refresh(void)
{
    dirty = true;
}

// ---- Routes ----

// Does "/apps/timer" match "/apps/:id"? Puts the parts with a name into `params`.
static bool matches(const char *pattern, const char *route, cJSON *params)
{
    while (*pattern && *route && *route != '?') {
        if (*pattern == ':') {
            char name[32], value[ROUTE_SIZE];
            size_t name_length = strcspn(++pattern, "/"), length = strcspn(route, "/?");
            if (length == 0 || name_length >= sizeof(name)) {
                return false;
            }
            snprintf(name, sizeof(name), "%.*s", (int)name_length, pattern);
            snprintf(value, sizeof(value), "%.*s", (int)length, route);
            cJSON_DeleteItemFromObjectCaseSensitive(params, name);
            cJSON_AddStringToObject(params, name, value);
            pattern += name_length;
            route += length;
        } else if (*pattern++ != *route++) {
            return false;
        }
    }
    return *pattern == '\0' && (*route == '\0' || *route == '?');
}

static const cJSON *find_screen(const app_t *app, const char *route, cJSON **params)
{
    const cJSON *screen;
    cJSON_ArrayForEach(screen, get(app->package, "screens")) {
        cJSON *found = cJSON_CreateObject();
        if (matches(screen->string, route, found)) {
            *params = found;
            return screen;
        }
        cJSON_Delete(found);
    }
    return NULL;
}

// ---- Drawing ----

static lv_obj_t *draw_picture(lv_obj_t *parent, const char *url, int size, void *user_data)
{
    // Only icons of apps, which are at .../apps/<id>/icon.png in the bucket
    char id[16];
    if (strncmp(url, RUNTIME_ICON, strlen(RUNTIME_ICON)) == 0) {
        strlcpy(id, url + strlen(RUNTIME_ICON), sizeof(id));
    } else {
        const char *folder = strstr(url, "/apps/");
        if (folder == NULL || sscanf(folder, "/apps/%15[a-z0-9_]/icon.png", id) != 1) {
            return NULL;
        }
    }
    const uint16_t *icon = packages_icon(id);
    return icon ? tile_create(parent, size, icon) : NULL;
}

static const cJSON *look_up_live(const char *path, void *page) { return system_live(((page_t *)page)->app, path); }

static void show(page_t *page, cJSON *document)
{
    if (!text_of(document, "title")[0]) {
        cJSON_DeleteItemFromObjectCaseSensitive(document, "title");
        cJSON_AddStringToObject(document, "title", page->app->name);
    }
    cJSON_Delete(page->refresh);
    page->refresh = cJSON_Duplicate(get(document, "refresh"), true);
    if (!bui_view_show(page->view, document)) {
        ESP_LOGE(TAG, "%s%s is not a screen", page->app->id, page->route);
    }
}

// Fill in the placeholders, and draw if the result is another one
static void update(page_t *page)
{
    cJSON *data = system_get_data(page->app, page->params);
    cJSON *document = template_expand(page->screen, data);
    cJSON_Delete(data);
    const char *defaults[][2] = {{"id", page->app->id}, {"route", page->route}, {"presentation", "push"}};
    for (int i = 0; i < 3; i++) {
        if (get(document, defaults[i][0]) == NULL) {
            cJSON_AddStringToObject(document, defaults[i][0], defaults[i][1]);
        }
    }
    char *text = cJSON_PrintUnformatted(document);
    if (text && page->shown && strcmp(text, page->shown) == 0) {
        cJSON_free(text);
        cJSON_Delete(document);
        return;
    }
    cJSON_free(page->shown);
    page->shown = text;
    show(page, document);
}

// A screen of the system's own on a page of an app: while loading, or instead of what cannot be loaded
static void show_note(page_t *page, const char *problem)
{
    cJSON *document = cJSON_Parse(
        problem ? "{\"id\":\"note\",\"route\":\"/\",\"presentation\":\"push\",\"body\":[{\"type\":\"empty_state\","
                  "\"icon\":\"warning\",\"button\":{\"label\":\"Try again\",\"action\":{\"type\":\"refresh\",\"keys\":[\"*\"]}}}]}"
                : "{\"id\":\"note\",\"route\":\"/\",\"presentation\":\"push\",\"body\":[{\"type\":\"empty_state\"}]}");
    cJSON *state = cJSON_GetArrayItem(get(document, "body"), 0);
    if (problem && page->screen == NULL && !wifi_is_set_up()) { // trying again would not help
        cJSON_ReplaceItemInObject(state, "button", cJSON_Parse(
            "{\"label\":\"Connect to Wi-Fi\",\"action\":{\"type\":\"call\",\"action_id\":\"system.network.open\"}}"));
    }
    cJSON_AddStringToObject(state, "title", problem ? problem : "Loading");
    show(page, document);
}

// ---- Screens and actions of an app's server ----

typedef struct {
    unsigned page;
    unsigned app; // instead, for a step of its boot
    bool as_device;
    char url[256];
    char *body; // for an action. NULL for a screen
} request_t;

// Of the app that is in front, or the launcher
static app_t *find_app(unsigned serial)
{
    return current && current->boot.serial == serial ? current : launcher && launcher->boot.serial == serial ? launcher : NULL;
}

static page_t *find_page(unsigned serial)
{
    for (page_t *page = pages; page; page = page->next) {
        if (page->serial == serial) {
            return page;
        }
    }
    return NULL;
}

// Load the icons of apps that a screen shows and the device does not have
static void load_icons(const cJSON *node, const char *base, int *left)
{
    const char *folder = strstr(text_of(node, "url"), "/apps/");
    char id[16], url[224];
    if (folder && *left > 0 && sscanf(folder, "/apps/%15[a-z0-9_]/icon.png", id) == 1) {
        box_lock();
        bool known = packages_icon(id) != NULL;
        box_unlock();
        if (!known) {
            (*left)--;
            snprintf(url, sizeof(url), "%s/%s/icon.png", base, id);
            net_answer_t answer = net_request(&(net_request_t){.url = url});
            if (answer.status == 200 && answer.data) {
                packages_keep_icon(id, (const uint8_t *)answer.data, answer.size);
            }
            free(answer.data);
        }
    }
    const cJSON *child;
    if (cJSON_IsObject(node) || cJSON_IsArray(node)) {
        cJSON_ArrayForEach(child, node) {
            load_icons(child, base, left);
        }
    }
}

static bool shares_key(const cJSON *keys, const cJSON *others)
{
    const cJSON *key, *other;
    cJSON_ArrayForEach(key, keys) {
        cJSON_ArrayForEach(other, others) {
            if (cJSON_Compare(key, other, true)) {
                return true;
            }
        }
    }
    return false;
}

static void invalidate(const app_t *app, const cJSON *keys)
{
    for (page_t *page = pages; page; page = page->next) {
        if (page->app == app && page->screen == NULL && shares_key(get(page->refresh, "keys"), keys)) {
            page->stale = true;
        }
    }
}

static void take_result(page_t *page, const cJSON *result)
{
    const char *message = text_of(get(result, "banner"), "text");
    if (is(result, "status", "ok")) {
        run_action(page->app, page, get(result, "then"), NULL, 0); // first, so that screens are loaded after what it does
        invalidate(page->app, get(result, "invalidate"));
        return;
    }
    if (is(result, "status", "invalid") && get(result, "field_errors")) {
        const char *error = cJSON_GetStringValue(get(result, "field_errors")->child);
        message = error ? error : message;
    }
    ui_alert("Not done", message[0] ? message : "Something went wrong.");
}

// A step of `boot` that asked the server is through. In the background a problem is only worth a line in the log.
static void take_boot_result(app_t *app, const cJSON *result, const char *problem)
{
    app->boot.requests--;
    if (problem == NULL && is(result, "status", "ok")) {
        app_t *before = booting;
        booting = app;
        run_action(app, NULL, get(result, "then"), NULL, 0);
        booting = before;
    } else {
        ESP_LOGW(TAG, "%s: a step of its boot failed: %s", app->id, problem ? problem : "refused");
        if (!app->boot.background) {
            app->boot.problem = problem ? problem : "The app could not start.";
        }
    }
    boot(app);
}

static void remote_job(void *arg)
{
    request_t *request = arg;
    const char *problem = net_join();
    const char *token = problem ? NULL : account_token();
    net_answer_t answer = {0};
    cJSON *json = NULL;
    if (token) {
        answer = net_request(&(net_request_t){
            .method = request->body ? "POST" : NULL,
            .url = request->url,
            .body = request->body,
            .token = token,
            .as_device = request->as_device,
        });
        json = answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    }
    if (answer.status == 409) {
        account_lost(); // the one conflict there is: this device has another owner, or none
    }
    if (answer.status == 200 && json && !request->body) {
        char base[160];
        int left = ICONS_MAX;
        box_lock();
        box_shared_get_text("packages", base, sizeof(base), "");
        box_unlock();
        load_icons(json, base, &left);
    }

    box_lock();
    if (problem == NULL && (answer.status != 200 || json == NULL)) {
        const char *message = text_of(get(json, "error"), "message");
        problem = !account_owner()[0] ? "This device is not paired."
                  : message[0]        ? message
                                      : "The server cannot be reached.";
    }
    app_t *app = request->app ? find_app(request->app) : NULL;
    page_t *page = request->app ? NULL : find_page(request->page);
    if (request->app) {
        if (app) {
            take_boot_result(app, json, problem);
        }
    } else if (page && request->body) {
        if (problem) {
            ui_alert("Not done", problem);
        } else {
            take_result(page, json);
        }
    } else if (page) {
        page->loading = false;
        cJSON_Delete(page->received);
        page->received = NULL;
        if (problem == NULL) {
            page->received = json;
            json = NULL;
        } else if (page->refresh == NULL) { // what is there already is better than a message
            page->received = cJSON_CreateString(problem);
        }
    } else if (request->body && problem == NULL) {
        sync_start(false); // the user has left before the answer, so do what it would have done
    }
    if (request->body && !request->app) {
        runtime_wait(false);
    }
    dirty = true;
    box_unlock();
    cJSON_Delete(json);
    free(answer.data);
    free(request->body);
    free(request);
}

// Takes `body` over. `page` is NULL for a step of the app's boot.
static void ask_server(app_t *app, page_t *page, const char *what, const char *path, char *body)
{
    const char *server = text_of(app->package, "server");
    request_t *request = calloc(1, sizeof(*request));
    if (request == NULL || server[0] != '/'
        || snprintf(request->url, sizeof(request->url), "%s/%s%s", server, what, path) >= sizeof(request->url)) {
        free(request);
        cJSON_free(body);
        if (page) {
            ui_alert("Not available here", "Update the device to see this.");
        }
        return;
    }
    if (page) {
        request->page = page->serial;
    } else {
        request->app = app->boot.serial;
        app->boot.requests++;
    }
    request->as_device = strncmp(server, "/mosaic/api/", 12) == 0; // no other app may learn the device's secret
    request->body = body;
    if (page == NULL) {
        // the first screen waits by itself
    } else if (body) {
        runtime_wait(true);
    } else {
        page->loading = true;
    }
    net_start(remote_job, request);
}

// ---- Actions ----

static void run_step(app_t *app, page_t *page, const cJSON *step, int nested)
{
    cJSON *template = cJSON_CreateArray();
    cJSON_AddItemReferenceToArray(template, (cJSON *)step);
    cJSON *data = system_get_data(app, page ? page->params : NULL);
    cJSON *actions = template_expand(template, data); // empty if its condition is not met
    cJSON_Delete(data);
    cJSON_Delete(template);
    const cJSON *action;
    cJSON_ArrayForEach(action, actions) {
        run_action(app, page, action, NULL, nested);
    }
    cJSON_Delete(actions);
}

// Steps of a package's `actions`. Each one sees what the ones before it have changed.
static void run_steps(app_t *app, page_t *page, const char *name, int nested)
{
    const cJSON *steps = get(get(app->package, "actions"), name), *step;
    if (steps == NULL || nested >= MAX_NESTED) {
        ESP_LOGW(TAG, "%s: cannot run '%s'", app->id, name);
        return;
    }
    cJSON_ArrayForEach(step, steps) {
        run_step(app, page, step, nested + 1);
    }
}

static void scroll(page_t *page, bool up)
{
    lv_obj_scroll_by_bounded(page->content, 0, up ? SCROLL : -SCROLL, LV_ANIM_ON);
}

// What buttons do on the page in front. Returns false if `id` is something else.
static bool call_page(page_t *page, const char *id, const cJSON *params)
{
    if (strcmp(id, "system.page.scroll") == 0) {
        scroll(page, is(params, "by", "up"));
    } else if (strcmp(id, "system.input.next") == 0) {
        bui_view_select_next(page->view);
    } else if (strcmp(id, "system.input.step") == 0) {
        const cJSON *by = get(params, "by");
        int steps = cJSON_IsNumber(by) ? by->valueint : 1;
        if (!bui_view_step(page->view, text_of(params, "name"), steps) && !text_of(params, "name")[0]) {
            scroll(page, steps > 0); // nothing is selected
        }
    } else {
        return false;
    }
    return true;
}

static void call(app_t *app, page_t *page, const char *id, cJSON *params, int nested)
{
    if (strncmp(id, "app.", 4) == 0 && app->code) {
        app->code->on_action(id + 4, (const box_values_t *)params);
        dirty = true;
    } else if (strncmp(id, "app.", 4) == 0) {
        run_steps(app, page, id + 4, nested);
        dirty = true;
    } else if (page && call_page(page, id, params)) {
        return;
    } else if (strncmp(id, "system.", 7) == 0) {
        const char *problem = system_call(app, id, params);
        if (problem && booting == app) {
            ESP_LOGW(TAG, "%s: %s: %s", app->id, id, problem);
        } else if (problem) {
            ui_alert("Not possible", problem);
        }
        dirty = true;
    } else if (page || booting == app) {
        char path[80];
        snprintf(path, sizeof(path), "/%.70s", id);
        ask_server(app, page, "actions", path, cJSON_PrintUnformatted(params));
    }
}

// `page` is NULL in the background
static void run_action(app_t *app, page_t *page, const cJSON *action, const cJSON *values, int nested)
{
    if (page == NULL && !is(action, "type", "call")) {
        return;
    }
    if (is(action, "type", "navigate")) {
        open_page(page->app, text_of(action, "route"));
    } else if (is(action, "type", "dismiss")) {
        ui_nav_pop();
    } else if (is(action, "type", "call") || is(action, "type", "submit")) {
        const cJSON *given = get(action, "params"), *item;
        cJSON *params = given    ? cJSON_Duplicate(given, true)
                        : values ? cJSON_Duplicate(values, true)
                                 : cJSON_CreateObject();
        cJSON_ArrayForEach(item, get(action, "extra")) {
            cJSON_DeleteItemFromObjectCaseSensitive(params, item->string);
            cJSON_AddItemToObject(params, item->string, cJSON_Duplicate(item, true));
        }
        call(app, page, text_of(action, "action_id"), params, nested);
        cJSON_Delete(params);
    } else if (is(action, "type", "refresh")) {
        if (strcmp(cJSON_GetStringValue(cJSON_GetArrayItem(get(action, "keys"), 0)) ?: "", "*") == 0) {
            page->stale = true; // from show_note()
            if (page->app->boot.problem) {
                boot_again(page->app);
            }
        }
        invalidate(page->app, get(action, "keys"));
    } else if (action) {
        ui_alert("Not available here", "This works on the website only.");
    }
}

// ---- What an app does when it opens: `boot` in its package ----

static const cJSON *boot_steps(const app_t *app)
{
    return get(get(app->package, "boot"), app->boot.background ? "async" : "sync");
}

// Go on with the steps until one has to wait for the server. `sync` comes first and holds back the first screen; `async`
// runs behind it. The app sees its own screens as soon as is_ready().
static void boot(app_t *app)
{
    app_t *before = booting;
    booting = app;
    while (!app->boot.done && app->boot.requests == 0 && app->boot.problem == NULL) {
        const cJSON *step = cJSON_GetArrayItem(boot_steps(app), app->boot.step++);
        if (step) {
            run_step(app, NULL, step, 0);
        } else if (!app->boot.background) {
            app->boot.background = true;
            app->boot.step = 0;
        } else {
            app->boot.done = true;
        }
    }
    booting = before;
    dirty = true;
}

static bool is_ready(app_t *app)
{
    if (!app->boot.background && app->boot.problem == NULL && lv_tick_elaps(app->boot.started) > BOOT_MS) {
        app->boot.problem = "This takes longer than it should.";
    }
    if (app == launcher && app->boot.problem) { // the way to everything else, so it never stays closed
        app->boot = (typeof(app->boot)){.serial = ++last_serial, .background = true};
        boot(app);
    }
    return app->boot.background;
}

static void boot_again(app_t *app)
{
    app->boot = (typeof(app->boot)){.serial = ++last_serial, .started = lv_tick_get()}; // late answers are ignored
    boot(app);
}

static void on_action(const cJSON *action, const cJSON *values, void *user_data)
{
    page_t *page = user_data;
    if (waiting == 0) {
        run_action(page->app, page, action, values, 0);
    }
}

void runtime_run(const char *id, const char *action)
{
    const package_t *package = packages_find(id);
    if (package == NULL || strncmp(action, "app.", 4) != 0) {
        return;
    }
    bool open = current && strcmp(current->id, id) == 0;
    app_t *app = open ? current : load_app(package);
    page_t *front = NULL;
    for (page_t *page = pages; open && page; page = page->next) {
        front = page->app == app && lv_obj_get_screen(page->content) == lv_screen_active() ? page : front;
    }
    run_steps(app, front, action + 4, 0);
    if (!open) {
        free_app(app);
    }
    dirty = true;
}

// ---- Buttons on the case ----

static void on_press(box_key_t key, box_press_t how)
{
    static const char *const names[] = {"plus", "minus", "power"};
    page_t *front = NULL;
    for (page_t *page = pages; page; page = page->next) {
        front = lv_obj_get_screen(page->content) == lv_screen_active() ? page : front;
    }
    cJSON *keys = NULL;
    const cJSON *action = NULL;
    if (front) {
        if (waiting || lv_obj_get_child_count(lv_layer_top())) { // a question is waiting for an answer
            return;
        }
        if (get(front->screen, "keys")) {
            cJSON *data = system_get_data(front->app, front->params);
            keys = template_expand(get(front->screen, "keys"), data);
            cJSON_Delete(data);
        }
        const cJSON *presses = get(keys, names[key]);
        // Without something of its own, holding a button is pressing it again and again
        action = how == BOX_PRESS_CLICK || get(presses, "hold") == NULL ? get(presses, "click")
                 : how == BOX_PRESS_HOLD                                ? get(presses, "hold")
                                                                        : NULL;
        if (action) {
            run_action(front->app, front, action, NULL, 0);
        } else if (key != BOX_KEY_POWER && get(presses, "hold") == NULL) {
            scroll(front, key == BOX_KEY_PLUS);
        }
    }
    if (key == BOX_KEY_POWER && action == NULL) {
        box_screen_sleep();
    }
    cJSON_Delete(keys);
}

// ---- Pages ----

static void on_deleted(lv_event_t *event)
{
    page_t *page = lv_event_get_user_data(event);
    bool last = true;
    for (page_t **link = &pages; *link;) {
        if (*link == page) {
            *link = page->next;
        } else {
            last &= (*link)->app != page->app;
            link = &(*link)->next;
        }
    }
    if (last && page->app == current) {
        lv_async_call(on_last_page_gone, (void *)(uintptr_t)current_serial);
    }
    cJSON_Delete(page->params);
    cJSON_Delete(page->refresh);
    cJSON_Delete(page->received);
    cJSON_free(page->shown);
    free(page);
}

// Its first picture
static void begin(page_t *page)
{
    page->held = page->stale = false;
    if (page->screen) {
        update(page);
    } else {
        show_note(page, NULL);
        cJSON_Delete(page->refresh);
        page->refresh = NULL;
        ask_server(page->app, page, "screens", page->route, NULL);
    }
}

static void open_page(app_t *app, const char *route)
{
    int count = 0;
    for (const page_t *page = pages; page; page = page->next) {
        count++;
    }
    if (count >= MAX_PAGES || route[0] != '/' || strlen(route) >= ROUTE_SIZE) {
        ESP_LOGW(TAG, "%s: cannot open '%s'", app->id, route);
        return;
    }
    page_t *page = calloc(1, sizeof(*page));
    LV_ASSERT_MALLOC(page);
    page->app = app;
    page->serial = ++last_serial;
    strlcpy(page->route, route, sizeof(page->route));
    page->screen = find_screen(app, route, &page->params);
    page->content = pages ? ui_page_push(app->name) : ui_page_root(app->name);
    page->next = pages;
    pages = page;
    page->view = bui_view_create(page->content, &(bui_host_t){on_action, draw_picture, page, look_up_live});
    lv_obj_add_event_cb(page->content, on_deleted, LV_EVENT_DELETE, page);
    if (is_ready(app)) {
        begin(page);
    } else {
        page->held = true;
        show_note(page, NULL);
    }
}

static void on_appear(page_t *page, bool first)
{
    if (!cJSON_IsTrue(get(page->refresh, "on_appear"))) {
        return;
    }
    const cJSON *key;
    cJSON_ArrayForEach(key, get(page->refresh, "keys")) {
        if (page->screen && cJSON_IsString(key)) {
            system_refresh(page->app, key->valuestring);
        }
    }
    if (page->screen == NULL && !first) {
        page->stale = true;
    }
}

// Drawing deletes everything on a page: not under a finger, a dialog that refers to it, or unsent input
static bool may_draw(const page_t *page)
{
    for (lv_indev_t *indev = lv_indev_get_next(NULL); indev; indev = lv_indev_get_next(indev)) {
        if (lv_indev_get_state(indev) == LV_INDEV_STATE_PRESSED || lv_indev_get_scroll_obj(indev)) {
            return false;
        }
    }
    return lv_obj_get_child_count(lv_layer_top()) == 0 && !bui_view_is_edited(page->view);
}

// A newer launcher from the bucket
static void replace_launcher(page_t *page)
{
    app_t *old = launcher;
    launcher = load_app(packages_find(old->id));
    launcher_changed = false;
    page->app = launcher;
    cJSON_Delete(page->params);
    page->params = NULL;
    page->screen = find_screen(launcher, "/", &page->params);
    free_app(old);
    loader_mark(launcher->id, launcher->name);
    boot(launcher);
    page->held = !is_ready(launcher); // the old picture stays until then
}

static void open_wifi(lv_event_t *event) { runtime_open_at("settings", "/wifi"); }

// How full the battery is, roughly, next to the time on the home screen. Green while it charges, red when it is nearly
// empty. Nothing without a battery. Returns what the next sign stands beside.
static lv_obj_t *show_battery(lv_obj_t *screen, lv_obj_t *title)
{
    enum { WIDTH = 40, HEIGHT = 22, EDGE = 2, GAP = 2, INSIDE = WIDTH - 2 * (EDGE + GAP), LOW = 15 };
    static lv_obj_t *frame, *level, *tip; // belong to the first page, which is never closed
    if (frame == NULL) {
        frame = ui_box(screen);
        lv_obj_set_size(frame, WIDTH, HEIGHT);
        lv_obj_set_style_border_width(frame, EDGE, 0);
        lv_obj_set_style_border_color(frame, UI_TEXT_2, 0);
        lv_obj_set_style_radius(frame, 7, 0);
        level = ui_box(frame);
        lv_obj_set_style_bg_opa(level, LV_OPA_COVER, 0);
        lv_obj_set_style_radius(level, 3, 0);
        lv_obj_set_pos(level, GAP, GAP);
        tip = ui_box(screen);
        lv_obj_set_size(tip, 3, 8);
        lv_obj_set_style_bg_color(tip, UI_TEXT_2, 0);
        lv_obj_set_style_bg_opa(tip, LV_OPA_COVER, 0);
        lv_obj_set_style_radius(tip, 1, 0);
    }
    box_battery_t battery = box_battery_read();
    lv_obj_set_hidden(frame, !battery.present);
    lv_obj_set_hidden(tip, !battery.present);
    if (!battery.present) {
        return title;
    }
    lv_obj_set_size(level, LV_MAX(battery.percent * INSIDE / 100, 3), HEIGHT - 2 * (EDGE + GAP));
    lv_obj_set_style_bg_color(level, battery.charging ? UI_GREEN : battery.percent <= LOW ? UI_RED : UI_TEXT, 0);
    lv_obj_align_to(frame, title, LV_ALIGN_OUT_RIGHT_MID, UI_GAP, 0);
    lv_obj_align_to(tip, frame, LV_ALIGN_OUT_RIGHT_MID, 1, 0);
    return tip;
}

// A small cloud next to the time on the home screen while the platform is out of reach. Without a saved network, the
// screen says so itself.
static void show_status(void)
{
    static lv_obj_t *cloud; // belongs to the first page, which is never closed
    page_t *home = pages;
    while (home && home->next) {
        home = home->next;
    }
    if (home == NULL || !home->visible || !box_screen_is_on()) {
        return;
    }
    lv_obj_t *beside = show_battery(lv_obj_get_screen(home->content), lv_obj_get_user_data(home->content));
    if (cloud == NULL) {
        cloud = ui_icon(lv_obj_get_screen(home->content), &ui_font_icons_32, UI_TEXT_2, UI_ICON_OFFLINE);
        lv_obj_set_clickable(cloud, true);
        lv_obj_set_ext_click_area(cloud, (UI_TOUCH - 32) / 2);
        lv_obj_add_event_cb(cloud, open_wifi, LV_EVENT_CLICKED, NULL);
    }
    lv_obj_align_to(cloud, beside, LV_ALIGN_OUT_RIGHT_MID, UI_GAP_S, 0);
    lv_obj_set_hidden(cloud, !net_is_cut_off() || !wifi_is_set_up());
}

static void on_live(lv_timer_t *timer)
{
    for (page_t *page = pages; page && box_screen_is_on(); page = page->next) {
        if (page->visible && !page->held) {
            bui_view_follow(page->view);
        }
    }
}

static void on_tick(lv_timer_t *timer)
{
    static int ticks;
    bool second = ++ticks % (1000 / TICK_MS) == 0;
    if (second) {
        if (box_clock_utc()) {
            struct timeval here; // set to the time of the place
            gettimeofday(&here, NULL);
            bui_set_utc_offset((here.tv_sec - box_clock_utc() + (here.tv_sec > box_clock_utc() ? 30 : -30)) / 60 * 60);
        }
        show_status();
    }
    page_t *front = NULL;
    for (page_t *page = pages; page; page = page->next) {
        bool visible = lv_obj_get_screen(page->content) == lv_screen_active();
        if (visible && !page->visible) {
            on_appear(page, page->shown == NULL && page->refresh == NULL);
            dirty = true;
        }
        page->visible = visible;
        front = visible ? page : front;
    }
    if (after_pairing.id[0] && account_owner()[0]) {
        runtime_open_at(after_pairing.id, after_pairing.route);
        after_pairing.id[0] = '\0';
        return;
    }
    if (front == NULL || !(dirty || second || front->stale) || !may_draw(front)) {
        return;
    }
    dirty = false;
    if (launcher_changed && front->app == launcher && front->next == NULL) {
        replace_launcher(front);
    }
    if (front->held) {
        if (is_ready(front->app)) {
            begin(front);
        } else if (front->noted != (front->app->boot.problem != NULL)) {
            show_note(front, front->app->boot.problem); // NULL after "Try again"
            front->noted = front->app->boot.problem != NULL;
        }
        return;
    }
    if (front->screen) {
        update(front);
        return;
    }
    if (front->received) {
        cJSON *received = front->received;
        front->received = NULL;
        if (cJSON_IsString(received)) {
            show_note(front, received->valuestring);
            cJSON_Delete(received);
        } else {
            show(front, received);
        }
    }
    if (front->stale && !front->loading) {
        front->stale = false;
        ask_server(front->app, front, "screens", front->route, NULL);
    }
}

void runtime_wait(bool begin)
{
    waiting += begin ? 1 : -1;
    for (page_t *page = pages; page; page = page->next) {
        lv_obj_set_style_opa(page->content, waiting ? LV_OPA_50 : LV_OPA_COVER, 0);
    }
    dirty = true;
}

void runtime_start(void)
{
    launcher = load_app(packages_find("home"));
    loader_mark(launcher->id, launcher->name);
    boot(launcher);
    open_page(launcher, "/");
    lv_timer_create(on_tick, TICK_MS, NULL);
    lv_timer_create(on_live, LIVE_MS, NULL);
    box_keys_set(on_press);
}
