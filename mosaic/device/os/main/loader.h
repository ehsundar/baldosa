// Runs one app at a time. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>

// Prepares the loader. If an app crashed or hung just before this start, tells the user.
void loader_init(void);

// Load an installed app and call its app_main(). Tells the user if that fails, and returns false.
bool loader_open(const char *id);

// Leave the app, or the system's own pages, and show the home screen.
void loader_go_home(void);
