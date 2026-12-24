// Native modules: installed ones are packages in /files/apps. See docs/modules.md for the format. Apps made of BUI
// screens are in packages.h.
// Call with the LVGL lock held unless noted otherwise.
#pragma once

#include "manifest.h"

#define PACKAGE_MAX (2 * 1024 * 1024)

void apps_init(void);

// Sorted by name. Pointers are valid until something is installed or removed.
int apps_count(void);
const manifest_t *apps_get(int index);
const manifest_t *apps_find(const char *id);

// Check and store a complete package, replacing another version, also one made of BUI screens. Only if we have signed it.
// From the store, `id` is the app it has to be and `etag` its tag there, for packages_get_tag(). Else both are NULL.
// Returns NULL, or what went wrong. Slow; can be called with or without the lock.
const char *apps_install(const uint8_t *package, size_t size, const char *id, const char *etag);

// Also deletes the app's data.
void apps_remove(const char *id);

// A package with the same id takes its place: only the code goes, what it has saved stays.
void apps_replaced(const char *id);

// The whole package in PSRAM, to be freed with free(). `code` points to the ELF file in it, and `manifest` is its JSON
// without the icon, to be deleted. NULL if it cannot be read or is not signed by us, and then `problem` says so.
uint8_t *apps_read(const char *id, const uint8_t **code, size_t *code_size, cJSON **manifest, const char **problem);

int apps_free_kb(void);
