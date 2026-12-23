// mosaic: the system that installs and runs apps. See docs/system.md.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "apps.h"
#include "box_system.h"
#include "bui.h"
#include "esp_heap_caps.h"
#include "loader.h"
#include "pages.h"

void pages_refresh(void)
{
    home_refresh();
    settings_page_refresh();
    store_page_refresh();
    app_page_refresh();
}

// ---- Console commands, used by ./dev ----

// Receive SIZE bytes over USB, in pieces of 1 KB. Returns a buffer in PSRAM, or NULL.
static uint8_t *receive(size_t size)
{
    uint8_t *data = size > 0 && size <= PACKAGE_MAX ? heap_caps_malloc(size, MALLOC_CAP_SPIRAM) : NULL;
    if (data == NULL) {
        printf("#FAILED invalid size\n");
        return NULL;
    }
    for (size_t done = 0; done < size;) {
        printf("#MORE\n");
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

// Install a package: "push SIZE"
static void on_push(const char *args)
{
    size_t size = atoi(args);
    loader_go_home();
    uint8_t *package = receive(size);
    if (package) {
        const char *problem = apps_install(package, size, NULL);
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

// Show a BUI document: "screen SIZE". Its actions are only printed, see mosaic/docs/platform.md.
static void on_screen(const char *args)
{
    size_t size = atoi(args);
    loader_go_home();
    char *json = (char *)receive(size);
    if (json && !bui_page_push(json, size, print_action, NULL)) {
        printf("#FAILED not a BUI screen\n");
    }
    free(json);
}

static void on_open(const char *args)
{
    if (!loader_open(args)) {
        printf("#FAILED cannot open '%s'\n", args);
    }
}

static void on_home(const char *args) { loader_go_home(); }

static void on_apps(const char *args)
{
    for (int i = 0; i < apps_count(); i++) {
        const manifest_t *app = apps_get(i);
        printf("%s, version %d, API %d, %d bytes\n", app->id, app->version, app->api, app->size);
    }
    printf("%d KB free\n", apps_free_kb());
}

static void show_address(const char *name, const char *args, const char *fallback)
{
    if (args[0]) {
        box_shared_set_text(name, args);
    }
    char address[160];
    box_shared_get_text(name, address, sizeof(address), fallback);
    printf("%s: %s\n", name, address);
}

static void on_store_address(const char *args) { show_address("store", args, "not set"); }
static void on_platform_address(const char *args) { show_address("platform", args, "https://ehsandar.dev"); }

void app_main(void)
{
    box_start();

    box_lock();
    apps_init();
    ui_nav_root(home_create());
    box_home_set(loader_go_home);
    loader_init();
    box_console_add("push", on_push);
    box_console_add("screen", on_screen);
    box_console_add("open", on_open);
    box_console_add("home", on_home);
    box_console_add("apps", on_apps);
    box_console_add("store", on_store_address);
    box_console_add("platform", on_platform_address);
    box_unlock();
}
