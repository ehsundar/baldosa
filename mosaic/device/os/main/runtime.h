// Runs apps made of BUI screens: opens their pages, fills in the placeholders, and carries out actions. Knows
// native modules only as something to open. See mosaic/docs/apps.md. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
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
} app_t;

// Shows the launcher. After packages_init().
void runtime_start(void);

// Open any installed app, or tell the user why not. Happens a moment later, because the caller may be on a page
// that this deletes.
void runtime_open(const char *id);
void runtime_go_home(void);

// Something that placeholders show may have changed. It is drawn when that disturbs nobody.
void runtime_refresh(void);

// An app was installed, replaced or removed.
void runtime_app_changed(const char *id);

// The page in front is dimmed and ignores touches between these two. They can be nested.
void runtime_wait(bool begin);
