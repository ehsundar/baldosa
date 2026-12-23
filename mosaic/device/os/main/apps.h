// App manager: installed apps are packages in /files/apps. See docs/apps.md for the format.
// Call with the LVGL lock held unless noted otherwise.
#pragma once

#include "manifest.h"

#define PACKAGE_MAX (2 * 1024 * 1024)

void apps_init(void);

// Sorted by name. Pointers are valid until something is installed or removed.
int apps_count(void);
const manifest_t *apps_get(int index);
const manifest_t *apps_find(const char *id);

// Check and store a complete package, replacing an older version. `sha256` may be NULL.
// Returns NULL, or what went wrong. Slow; can be called with or without the lock.
const char *apps_install(const uint8_t *package, size_t size, const char *sha256);

// Also deletes the app's data.
void apps_remove(const char *id);

// The whole package in PSRAM, to be freed with free(), or NULL. `code` points to the ELF file in it.
uint8_t *apps_read(const char *id, const uint8_t **code, size_t *code_size);

int apps_free_kb(void);
