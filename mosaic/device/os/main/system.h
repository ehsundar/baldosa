// What the system offers to apps: the values of placeholders, and the actions that start with "system.". The list is
// mosaic/contracts/system.json, explained in mosaic/docs/apps.md. Call with the LVGL lock held.
#pragma once

#include "cJSON.h"
#include "runtime.h"

#define SYSTEM_API         7 // `api` in system.json
#define SYSTEM_DATA_FOLDER "/files/data"

// Everything this app may see. `route` has the parameters of its route and is copied; it may be NULL.
cJSON *system_get_data(const app_t *app, const cJSON *route);

// The value of a `$live` path now, or NULL. It belongs to the system and is only valid until the lock is given back.
const cJSON *system_live(const app_t *app, const char *path);

// Carry out an action. Returns NULL, or why the app may not or cannot do that.
const char *system_call(app_t *app, const char *id, const cJSON *params);

// Something the app shows with refresh.on_appear, by its key: ask for it again.
void system_refresh(const app_t *app, const char *key);

// What the app has saved. Free the result.
cJSON *system_load(const char *id);
void system_forget(const char *id);
void system_stop_timer(const char *id);

// Is any timer running? A restart would lose it.
bool system_has_timer(void);

void system_init(void);
