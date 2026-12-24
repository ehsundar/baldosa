// What the system knows about a native module (mosaic/docs/modules.md). Apps made of BUI screens are in packages.h.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define ICON_SIZE 124 // pixels. Shown at this size on the app's page, and smaller elsewhere

typedef struct cJSON cJSON;

typedef struct {
    char id[16]; // a-z, 0-9 and _, so it is safe as a file name
    char name[32];
    char summary[256];
    int version;    // counts up with every release
    int api;        // BOX_API it was built with
    uint16_t icon[ICON_SIZE * ICON_SIZE]; // RGB565, fills the whole square
    int size;       // of the package in bytes
    bool from_store; // not installed over USB
} manifest_t;

// a-z, 0-9 and _, starting with a letter, at most 15 characters
bool manifest_id_is_valid(const char *id);

// Returns false if anything required is missing or invalid.
bool manifest_parse(const cJSON *json, manifest_t *manifest);

// Can this system run the app?
bool manifest_is_compatible(const manifest_t *manifest);
