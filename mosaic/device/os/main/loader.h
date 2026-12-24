// Runs native modules, one at a time. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
#include "cJSON.h"

void loader_init(void);

// Remember what is running, in memory that survives a crash. NULL for nothing in particular.
void loader_mark(const char *id, const char *name);

// The app that was running if the board just restarted because of a crash or a hang. NULL if not. Both texts are
// valid until something else is marked.
const char *loader_crashed(const char **name);

// Load an installed module and call its app_main(). Tells the user if that fails, and returns false.
bool loader_open(const char *id);

// Its id, or NULL if no module is loaded.
const char *loader_running(void);

// Another number every time a module is opened, and 0 if none is. For answers that come later.
unsigned loader_serial(void);

// What its app.json says, without the icon. Only once, and only for a module with screens: else NULL. Free it.
cJSON *loader_take_manifest(void);

// Unload the module, if there is one. Its screens must be gone already.
void loader_close(void);
