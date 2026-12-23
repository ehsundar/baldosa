// Store: a folder on any web server with catalog.json and the packages. See docs/apps.md.
// Call with the LVGL lock held. The slow work happens in a task of its own.
#pragma once

#include "manifest.h"

// The catalogue's entry for an app, or NULL. Valid until the catalogue is loaded again.
const manifest_t *store_find(const char *id);

// Download and install in the background, even if the user leaves the store.
void store_install(const char *id);

// 0-100 while the app waits or is being installed, otherwise -1.
int store_progress(const char *id);
