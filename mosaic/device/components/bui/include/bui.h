// Draws a Baldosa UI (BUI) document as a page made of the UI kit. For the system only, not for apps.
// The protocol is in bui/docs/server-driven-ui.md, what differs on this device in mosaic/docs/platform.md.
// Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include "cJSON.h"
#include "lvgl.h"

#define BUI_VERSION "1.0" // for the Baldosa-UI header

// The user triggered an action, after confirming it if necessary. `action` is the BUI action object.
// `values` has the form's values for `submit` and is NULL otherwise. Both are valid during the call.
// `dismiss` is handled here and never arrives.
typedef void (*bui_action_cb_t)(const cJSON *action, const cJSON *values, void *user_data);

// Draw a picture, at most `size` pixels wide and high. Returns NULL if there is none for this URL.
typedef lv_obj_t *(*bui_picture_cb_t)(lv_obj_t *parent, const char *url, int size, void *user_data);

// The value of `{"$live": path}` now, or NULL. Only valid until the lock is given back.
typedef const cJSON *(*bui_live_cb_t)(const char *path, void *user_data);

typedef struct {
    bui_action_cb_t on_action;
    bui_picture_cb_t picture; // may be NULL
    void *user_data;
    bui_live_cb_t live;       // may be NULL
} bui_host_t;

typedef struct bui_view bui_view_t;

// Draws documents into `content`, which is a page of the UI kit. Freed together with it.
bui_view_t *bui_view_create(lv_obj_t *content, const bui_host_t *host);

// Draw a document instead of the one before, which is deleted. Takes the new one over, also when it is
// not a screen, and then returns false. Never call it from an event of something on the page.
bool bui_view_show(bui_view_t *view, cJSON *document);

// Draw what `$live` values have changed, and nothing else. Often: 20 times a second makes a sound look alive.
void bui_view_follow(bui_view_t *view);

// How far the clock here is ahead of UTC, in seconds. For times of day.
void bui_set_utc_offset(int seconds);

// Has the user changed a form that waits for its button? Drawing again would undo that.
bool bui_view_is_edited(const bui_view_t *view);

// For devices with buttons. Select the next input of the page, or none after the last one.
void bui_view_select_next(bui_view_t *view);

// Change an input as if the user had: a stepper by `by` steps, a toggle on or off, a choice to a later or an earlier
// option. Without a name, the selected one. Returns false if there is none.
bool bui_view_step(bui_view_t *view, const char *name, int by);

// Open a screen document as a new page. Returns false, without opening anything, if it is not one.
bool bui_page_push(const char *json, size_t size, bui_action_cb_t on_action, void *user_data);
