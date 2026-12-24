#include "sync.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "account.h"
#include "apps.h"
#include "box_system.h"
#include "cJSON.h"
#include "esp_log.h"
#include "manifest.h"
#include "net.h"
#include "packages.h"
#include "runtime.h"
#include "update.h"

#define MAX_APPS     40
#define REMOVED_SIZE 400 // ids of deleted apps the server does not know about yet, each with a comma

static const char *TAG = "sync";

// ---- The bucket ----

// Download an app unless the device has the bucket's version. Returns NULL, or what went wrong.
static const char *fetch(const char *id, bool *changed)
{
    char base[160], url[224], etag[PACKAGE_TAG_SIZE];
    *changed = false;
    box_lock();
    box_shared_get_text("packages", base, sizeof(base), "");
    packages_get_tag(id, etag);
    box_unlock();
    if (!base[0]) {
        return "The store cannot be reached."; // no server has ever said where the bucket is
    }
    snprintf(url, sizeof(url), "%s/%s/app.json", base, id);
    net_answer_t answer = net_request(&(net_request_t){.url = url, .etag = etag});
    const char *problem = NULL;
    if (answer.status == 200 && answer.data) {
        problem = packages_install(id, answer.data, answer.size, answer.etag, changed);
    } else if (answer.status != 304) {
        problem = "The download failed.";
    }
    if (problem) {
        ESP_LOGW(TAG, "%s: %s", id, problem);
    }
    free(answer.data);
    return problem;
}

// ---- The server's list ----

static cJSON *describe(const char *removed)
{
    cJSON *body = cJSON_CreateObject();
    cJSON *installed = cJSON_AddObjectToObject(body, "installed"), *gone = cJSON_AddArrayToObject(body, "removed");
    box_lock();
    for (int i = 0; i < packages_count(); i++) {
        if (!packages_get(i)->system) {
            cJSON_AddNumberToObject(installed, packages_get(i)->id, packages_get(i)->version);
        }
    }
    box_unlock();
    char ids[REMOVED_SIZE], *rest = ids;
    strlcpy(ids, removed, sizeof(ids));
    for (char *id; (id = strsep(&rest, ","));) {
        if (id[0]) {
            cJSON_AddItemToArray(gone, cJSON_CreateString(id));
        }
    }
    return body;
}

// The apps this device should have, or NULL if the server did not say
static cJSON *ask(void)
{
    char removed[REMOVED_SIZE], now[REMOVED_SIZE];
    box_lock();
    box_shared_get_text("removed", removed, sizeof(removed), "");
    box_unlock();
    cJSON *description = describe(removed);
    char *body = cJSON_PrintUnformatted(description);
    cJSON_Delete(description);
    net_answer_t answer = net_request(&(net_request_t){
        .method = "POST", .url = "/mosaic/api/v1/device/apps", .body = body, .as_device = true});
    cJSON_free(body);
    cJSON *json = answer.status == 200 && answer.data ? cJSON_ParseWithLength(answer.data, answer.size) : NULL;
    free(answer.data);
    cJSON *apps = cJSON_DetachItemFromObjectCaseSensitive(json, "apps");
    cJSON_Delete(json);
    if (!cJSON_IsArray(apps)) {
        cJSON_Delete(apps);
        return NULL;
    }
    box_lock();
    box_shared_get_text("removed", now, sizeof(now), "");
    if (removed[0] && strcmp(now, removed) == 0) { // nothing else was deleted meanwhile
        box_shared_set_text("removed", "");
    }
    box_unlock();
    return apps;
}

static bool contains(const cJSON *apps, const char *id)
{
    const cJSON *app;
    cJSON_ArrayForEach(app, apps) {
        if (cJSON_IsString(app) && strcmp(app->valuestring, id) == 0) {
            return true;
        }
    }
    return false;
}

static int follow(const cJSON *wanted)
{
    int changes = 0;
    box_lock();
    char pending[REMOVED_SIZE];
    box_shared_get_text("removed", pending, sizeof(pending), "");
    for (int i = packages_count() - 1; i >= 0; i--) {
        char id[16];
        strlcpy(id, packages_get(i)->id, sizeof(id));
        if (!packages_get(i)->system && packages_is_from_store(id) && !contains(wanted, id)) {
            ESP_LOGI(TAG, "%s is not installed any more", id);
            packages_remove(id);
            changes++;
        }
    }
    box_unlock();
    const cJSON *app;
    cJSON_ArrayForEach(app, wanted) {
        const char *id = cJSON_GetStringValue(app);
        if (id == NULL || !manifest_id_is_valid(id) || strstr(pending, id)) {
            continue;
        }
        box_lock();
        bool present = packages_find(id) || apps_find(id); // what a developer has installed is left alone
        box_unlock();
        bool changed = false;
        if (!present) {
            fetch(id, &changed);
        }
        changes += changed;
    }
    return changes;
}

int sync_run(void) { return sync_with(account_register()); }

int sync_with(bool registered)
{
    char ids[MAX_APPS][16];
    int changes = 0;
    // The bucket is also asked when the server is down
    box_lock();
    int count = 0;
    for (int i = 0; i < packages_count() && count < MAX_APPS; i++) {
        const package_t *package = packages_get(i);
        if (package->system || packages_is_from_store(package->id)) {
            strlcpy(ids[count++], package->id, sizeof(ids[0]));
        }
    }
    bool paired = account_owner()[0] != '\0';
    box_unlock();

    int reached = 0;
    for (int i = 0; i < count; i++) {
        bool changed;
        reached += fetch(ids[i], &changed) == NULL;
        changes += changed;
    }
    if (registered && paired) {
        cJSON *wanted = ask();
        int followed = wanted ? follow(wanted) : 0;
        cJSON_Delete(wanted);
        if (followed) {
            cJSON_Delete(ask()); // report the versions that are new
        }
        changes += followed;
    }
    ESP_LOGI(TAG, "%d of %d apps checked, %d changes", reached, count, changes);
    return reached || changes ? changes : -1;
}

// ---- Jobs ----

static void sync_job(void *tell)
{
    const char *problem = net_join();
    int changes = problem ? -1 : sync_run();
    bool update = tell && problem == NULL && update_check(true); // asks about the restart by itself
    box_lock();
    if (tell && update && changes <= 0) {
        runtime_wait(false);
    } else if (tell) {
        char text[64];
        snprintf(text, sizeof(text), changes == 1 ? "1 app is new or updated." : "%d apps are new or updated.", changes);
        runtime_wait(false);
        ui_alert(changes < 0 ? "Not checked" : "Up to date", problem       ? problem
                                                             : changes < 0 ? "The store cannot be reached."
                                                             : changes     ? text
                                                                           : "There is nothing new.");
    }
    runtime_refresh();
    box_unlock();
}

void sync_start(bool tell)
{
    if (tell) {
        runtime_wait(true);
    }
    net_start(sync_job, (void *)(intptr_t)tell);
}

static void install_job(void *arg)
{
    char *id = arg;
    bool changed;
    const char *problem = net_join();
    if (problem == NULL) {
        problem = fetch(id, &changed);
    }
    if (problem == NULL) {
        cJSON_Delete(ask()); // reports the version
    }
    box_lock();
    if (problem) {
        ui_alert("Not installed yet", problem); // the next check tries again, because the server has it on its list
    }
    runtime_wait(false);
    box_unlock();
    free(id);
}

// An app that was deleted and is wanted again
static void forget_removed(const char *id)
{
    char removed[REMOVED_SIZE], kept[REMOVED_SIZE] = "", *rest = removed;
    box_shared_get_text("removed", removed, sizeof(removed), "");
    if (removed[0] == '\0') {
        return;
    }
    for (char *other; (other = strsep(&rest, ","));) {
        if (other[0] && strcmp(other, id) != 0) {
            strlcat(kept, other, sizeof(kept));
            strlcat(kept, ",", sizeof(kept));
        }
    }
    box_shared_set_text("removed", kept);
}

void sync_install(const char *id)
{
    forget_removed(id);
    char *copy = strdup(id);
    if (copy) {
        runtime_wait(true);
        net_start(install_job, copy);
    }
}

static void removed_job(void *unused)
{
    if (net_join() == NULL) {
        cJSON_Delete(ask());
    }
}

void sync_removed(const char *id)
{
    char removed[REMOVED_SIZE];
    box_shared_get_text("removed", removed, sizeof(removed), "");
    if (strlcat(removed, id, sizeof(removed)) < sizeof(removed) - 1) {
        strlcat(removed, ",", sizeof(removed));
        box_shared_set_text("removed", removed);
    }
    if (account_owner()[0]) {
        net_start(removed_job, NULL);
    }
}
