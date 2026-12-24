// Keeps the apps up to date with the bucket, and with what the server says is installed (mosaic/docs/apps.md).
#pragma once

#include <stdbool.h>

// Look for changes in the background. `tell` shows the result. Call with the LVGL lock held.
void sync_start(bool tell);

// Get one app now. The page in front waits for it. Call with the LVGL lock held.
void sync_install(const char *id);

// The user deleted an app: tell the server, now or whenever it can be reached. Call with the LVGL lock held.
void sync_removed(const char *id);

// The server's name for the list of apps this device should have. If it is another than the last one, someone has
// changed the list on the website, and the device follows in the background. Call with the LVGL lock held.
void sync_notice(const char *revision);

// For network jobs, connected and without the lock. Returns how many apps are new or different, or -1.
int sync_run(void);

// The same if the device has just told the server that it is there. `registered`: whether that worked.
int sync_with(bool registered);
