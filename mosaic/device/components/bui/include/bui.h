// Draws a Baldosa UI (BUI) document as a page made of the UI kit. For the system only, not for apps.
// The protocol is in bui/docs/server-driven-ui.md, what differs on this device in mosaic/docs/platform.md.
// Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include "cJSON.h"

#define BUI_VERSION "1.0" // for the Baldosa-UI header

// The user triggered an action, after confirming it if necessary. `action` is the BUI action object.
// `values` has the form's values for `submit` and is NULL otherwise. Both are valid during the call.
// `dismiss` is handled here and never arrives.
typedef void (*bui_action_cb_t)(const cJSON *action, const cJSON *values, void *user_data);

// Open a screen document as a new page. Returns false, without opening anything, if it is not one.
bool bui_page_push(const char *json, size_t size, bui_action_cb_t on_action, void *user_data);
