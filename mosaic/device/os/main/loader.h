// Runs native modules, one at a time. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>

void loader_init(void);

// Remember what is running, in memory that survives a crash. NULL for nothing in particular.
void loader_mark(const char *id, const char *name);

// The app that was running if the board just restarted because of a crash or a hang. NULL if not. Both texts are
// valid until something else is marked.
const char *loader_crashed(const char **name);

// Load an installed module and call its app_main(). Tells the user if that fails, and returns false.
bool loader_open(const char *id);

// Unload the module, if there is one. Its screens must be gone already.
void loader_close(void);
