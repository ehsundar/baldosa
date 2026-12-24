// mosaic: the system that installs and runs apps. See docs/system.md.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "account.h"
#include "apps.h"
#include "box_system.h"
#include "bui.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "loader.h"
#include "notify.h"
#include "packages.h"
#include "runtime.h"
#include "splash.h"
#include "sync.h"
#include "system.h"
#include "update.h"

#define FIRST_SYNC_MS 3000 // after the start, so that the launcher is there first
#define LOAD_STACK    6144

// ---- Console commands, used by ./dev ----

static int drop_log(const char *format, va_list args) { return 0; }

// Receive SIZE bytes over USB, in pieces of 1 KB. Returns a buffer in PSRAM, or NULL.
static uint8_t *receive_pieces(size_t size)
{
    uint8_t *data = size > 0 && size <= PACKAGE_MAX ? heap_caps_malloc(size, MALLOC_CAP_SPIRAM) : NULL;
    if (data == NULL) {
        printf("#FAILED invalid size\n");
        return NULL;
    }
    for (size_t done = 0; done < size;) {
        printf("\n#MORE\n"); // whatever was printed before may have been cut off
        fflush(stdout);
        size_t piece = LV_MIN(size - done, 1024);
        if (!box_console_read(data + done, piece)) {
            printf("#FAILED data missing\n");
            free(data);
            return NULL;
        }
        done += piece;
    }
    return data;
}

static uint8_t *receive(size_t size)
{
    vprintf_like_t log = esp_log_set_vprintf(drop_log); // lines of other tasks would end up between the answers
    uint8_t *data = receive_pieces(size);
    esp_log_set_vprintf(log);
    return data;
}

// Install an app or a module: "push SIZE"
static void on_push(const char *args)
{
    size_t size = atoi(args);
    runtime_go_home();
    uint8_t *package = receive(size);
    if (package) {
        bool changed = true;
        const char *problem = package[0] == '{' ? packages_install(NULL, (char *)package, size, NULL, &changed)
                                                : apps_install(package, size);
        if (problem == NULL && !changed) {
            problem = "the board has a newer version, or this one in its firmware";
        }
        free(package);
        if (problem) {
            printf("#FAILED %s\n", problem);
        }
    }
}

static void print_action(const cJSON *action, const cJSON *values, void *user_data)
{
    char *text = cJSON_PrintUnformatted(action), *form = values ? cJSON_PrintUnformatted(values) : NULL;
    printf("action %s%s%s\n", text, form ? " with " : "", form ? form : "");
    cJSON_free(text);
    cJSON_free(form);
}

// Show a BUI document: "screen SIZE". Its actions are only printed.
static void on_screen(const char *args)
{
    size_t size = atoi(args);
    runtime_go_home();
    char *json = (char *)receive(size);
    if (json && !bui_page_push(json, size, print_action, NULL)) {
        printf("#FAILED not a BUI screen\n");
    }
    free(json);
}

static void on_open(const char *args)
{
    if (packages_find(args) || apps_find(args)) {
        runtime_open(args);
    } else {
        printf("#FAILED there is no '%s'\n", args);
    }
}

static void on_home(const char *args) { runtime_go_home(); }
static void on_sync(const char *args) { sync_start(false); }

// Show a notification, as if the server had sent it: "notify APP ROUTE TITLE". Without these, ask the server now.
static void on_notify(const char *args)
{
    char app[16], route[128];
    int length = 0;
    if (args[0] == '\0') {
        notify_check();
    } else if (sscanf(args, "%15s %127s %n", app, route, &length) == 2 && args[length]) {
        notify_show(app, route, args + length, "", "notice");
    } else {
        printf("#FAILED which app, route and title?\n");
    }
}

// Replace the system: "update URL"
static void on_update(const char *args)
{
    if (args[0]) {
        update_start(args);
    } else {
        printf("#FAILED which address?\n");
    }
}

static void on_apps(const char *args)
{
    for (int i = 0; i < packages_count(); i++) {
        const package_t *app = packages_get(i);
        printf("%s, version %d, %u bytes%s%s\n", app->id, app->version, (unsigned)app->size,
               app->system ? ", system" : "", app->downloaded ? ", downloaded" : "");
    }
    for (int i = 0; i < apps_count(); i++) {
        const manifest_t *app = apps_get(i);
        printf("%s, version %d, module for API %d, %d bytes\n", app->id, app->version, app->api, app->size);
    }
    printf("%d KB free\n", apps_free_kb());
}

static void on_platform_address(const char *args)
{
    if (args[0]) {
        box_shared_set_text("platform", args);
        account_moved();
    }
    char address[160];
    box_shared_get_text("platform", address, sizeof(address), "https://ehsandar.dev");
    printf("platform: %s\n", address);
}

// ---- Start ----

// An app that crashed or hung has restarted the board. If it was one of the system's own that came from the bucket,
// the version in the firmware takes over, or the device might never get past it.
static void report_crash(void)
{
    char message[96];
    if (update_failed()) { // that was the new system's fault, not the app's
        snprintf(message, sizeof(message), "Version %s did not work. The one before is back.", update_failed());
        ui_alert("Update undone", message);
        return;
    }
    const char *name, *id = loader_crashed(&name);
    if (id == NULL) {
        return;
    }
    bool reverted = packages_revert(id);
    char title[48];
    snprintf(title, sizeof(title), "%s stopped", name);
    ui_alert(title, reverted ? "It ran into a problem. An older version is used instead."
                             : "It ran into a problem and was closed.");
}

static void on_first_sync(lv_timer_t *timer)
{
    char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE];
    if (box_wifi_names(names) > 0) {
        sync_start(false);
    }
}

// Reads all apps while the display powers up, which is mostly waiting. Later it would make the splash screen
// stutter: drawing stops whenever the flash is read.
static void load_apps(void *main_task)
{
    apps_init();
    while (!lv_is_initialized()) { // by box_start(). Icons are decoded with LVGL
        vTaskDelay(pdMS_TO_TICKS(5));
    }
    packages_init();
    xTaskNotifyGive(main_task);
    vTaskDelete(NULL);
}

void app_main(void)
{
    if (xTaskCreate(load_apps, "load", LOAD_STACK, xTaskGetCurrentTaskHandle(), 1, NULL) != pdPASS) {
        abort();
    }
    box_start();
    splash_start();

    ulTaskNotifyTake(pdTRUE, portMAX_DELAY); // until all apps are loaded
    loader_init();
    splash_finish();

    box_lock();
    system_init();
    update_init();
    report_crash();
    runtime_start();
    notify_init();
    box_home_set(runtime_go_home);
    lv_timer_set_repeat_count(lv_timer_create(on_first_sync, FIRST_SYNC_MS, NULL), 1);
    box_console_add("push", on_push);
    box_console_add("screen", on_screen);
    box_console_add("open", on_open);
    box_console_add("home", on_home);
    box_console_add("apps", on_apps);
    box_console_add("sync", on_sync);
    box_console_add("update", on_update);
    box_console_add("notify", on_notify);
    box_console_add("platform", on_platform_address);
    box_unlock();
}
