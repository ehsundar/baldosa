// Apps made of BUI screens. See mosaic/docs/apps.md. The system's own are part of the firmware; a newer version
// from the bucket is used instead. All others are files. Call with the LVGL lock held unless noted otherwise.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "cJSON.h"

#define PACKAGE_JSON_MAX (128 * 1024)
#define PACKAGE_TAG_SIZE 80

typedef struct {
    char id[16];
    char name[32];
    int version;
    size_t size;
    bool system;     // one of the system's own: it cannot be removed and may change the device
    bool downloaded; // it is a file, not the one in the firmware
    cJSON *json;     // everything but the icon
    uint16_t *icon;  // ICON_SIZE x ICON_SIZE pixels in RGB565
} package_t;

// After apps_init(), which opens the storage.
void packages_init(void);

// The system's own first, then by name. Pointers are valid until something is installed or removed.
int packages_count(void);
const package_t *packages_get(int index);
const package_t *packages_find(const char *id);

// Store a package. From the bucket, `id` is the app it has to be and `etag` its tag there; over USB both are NULL. Returns
// NULL, or why not. `changed` tells if the app is another now. An older version than the present one replaces it only if
// it is from the bucket and not the system's own: the store went back to it. Can be called with or without the lock.
const char *packages_install(const char *id, const char *json, size_t size, const char *etag, bool *changed);

// Also deletes what the app has saved. Not for the system's own.
void packages_remove(const char *id);

// Forget a downloaded version of a system app because it crashed. Returns false if there is none.
bool packages_revert(const char *id);

// What the bucket called the version that was looked at last, or an empty text. Also for native modules.
void packages_get_tag(const char *id, char etag[PACKAGE_TAG_SIZE]);

// Remember it, after looking at an app. NULL forgets it: the app is not from the bucket, or not there any more.
void packages_save_tag(const char *id, const char *etag);

// Did it come from the bucket? What a developer has installed over USB is left alone.
bool packages_is_from_store(const char *id);

// Icon of any app: installed, or seen in the store. NULL if there is none.
const uint16_t *packages_icon(const char *id);

// Remember the icon of an app that is not installed. Can be called with or without the lock.
void packages_keep_icon(const char *id, const uint8_t *png, size_t size);
