// Runs apps made of BUI screens: opens their pages, fills in the placeholders, and carries out actions. Knows
// native modules only as something to open. See mosaic/docs/apps.md. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
#include <stdint.h>
#include "box.h"
#include "cJSON.h"

#define RUNTIME_ICON "mosaic:icon/" // followed by an app's id: a picture that every screen can show

// What system.c needs to know about the app that asks
typedef struct {
    char id[16];
    char name[32];
    int version;
    bool system;
    cJSON *package; // its own copy, because the installed one may be replaced while it runs
    cJSON *data;    // what it has saved
    const box_screens_t *code; // of a native module, which fills in the values and gets the actions. Else NULL
    struct {
        unsigned serial;  // requests know the app by this, because it may be gone when they are done
        bool background;  // the part that is running: `sync` first, then `async`
        int step;         // the next one
        int requests;     // under way
        uint32_t started;
        const char *problem; // why `sync` ended early
        bool done;
    } boot;
} app_t;

// Shows the launcher. After packages_init().
void runtime_start(void);

// Open any installed app, or tell the user why not. Happens a moment later, because the caller may be on a page
// that this deletes.
void runtime_open(const char *id);

// The same at one of its screens. An app that is not installed is shown in the store instead.
void runtime_open_at(const char *id, const char *route);

// Is this the app in front? Not true for one that only runs an action in the background.
bool runtime_is_in_front(const app_t *app);

// Run one of an app's own `actions` ("app.<name>"), whether it is open or not. In the background it cannot open pages.
void runtime_run(const char *id, const char *action);
void runtime_go_home(void);

// Something that placeholders show may have changed. It is drawn when that disturbs nobody.
void runtime_refresh(void);

// An app was installed, replaced or removed.
void runtime_app_changed(const char *id);

// The page in front is dimmed and ignores touches between these two. They can be nested.
void runtime_wait(bool begin);
