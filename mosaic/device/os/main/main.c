// mosaic: the system that installs and runs apps. See docs/system.md.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "apps.h"
#include "box_system.h"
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

// Receive a package over USB and install it: "push SIZE", then the data in pieces of 1 KB.
static void on_push(const char *args)
{
    size_t size = atoi(args);
    uint8_t *package = size > 0 && size <= PACKAGE_MAX ? heap_caps_malloc(size, MALLOC_CAP_SPIRAM) : NULL;
    if (package == NULL) {
        printf("#FAILED invalid size\n");
        return;
    }
    loader_go_home();
    for (size_t done = 0; done < size;) {
        printf("#MORE\n");
        fflush(stdout);
        size_t piece = LV_MIN(size - done, 1024);
        if (!box_console_read(package + done, piece)) {
            printf("#FAILED data missing\n");
            free(package);
            return;
        }
        done += piece;
    }
    const char *problem = apps_install(package, size, NULL);
    free(package);
    if (problem) {
        printf("#FAILED %s\n", problem);
    }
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

static void on_store_address(const char *args)
{
    if (args[0]) {
        box_shared_set_text("store", args);
    }
    char address[160];
    box_shared_get_text("store", address, sizeof(address), "not set");
    printf("store: %s\n", address);
}

void app_main(void)
{
    box_start();

    box_lock();
    apps_init();
    ui_nav_root(home_create());
    box_home_set(loader_go_home);
    loader_init();
    box_console_add("push", on_push);
    box_console_add("open", on_open);
    box_console_add("home", on_home);
    box_console_add("apps", on_apps);
    box_console_add("store", on_store_address);
    box_unlock();
}
