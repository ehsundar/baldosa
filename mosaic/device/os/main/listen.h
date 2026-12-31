// Listening: what is said near the device goes to the server, which answers with the words (scribe/docs/scribe.md §2).
// A service of the system, like the timer: it goes on when the app that started it is closed, with a red dot on every
// screen, and is off after a restart. From start to stop is a session, which the server keeps as one. Call with the LVGL
// lock held.
#pragma once

#include <stdbool.h>
#include "cJSON.h"

// With `record` the server also keeps the sound of this session. Returns NULL, or why it cannot.
const char *listen_start(bool record);
void listen_stop(void); // what was heard until now is still sent
bool listen_is_on(void);
bool listen_is_busy(void); // it is on, or stopped a while ago with something left to send

// `listen` for placeholders. Free it.
cJSON *listen_describe(void);

// The value of `listen.level`, `listen.lines` or `listen.open` now, or NULL. Belongs to this file; valid until the lock is
// given back.
const cJSON *listen_live(const char *name);

void listen_print(void); // for the console
void listen_init(void);
