// What is on the wall, and how it looks: chunks of tiles, drawn into a picture of the whole screen. No LVGL here, so that
// ./dev test can check it.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "grid.h"

#define WALL_SIZE   480 // pixels on each side of the screen
#define WALL_CHUNKS 20  // kept in memory. A screen shows at most 16
#define WALL_LEVELS 6
#define WALL_TITLE  64

typedef struct { uint8_t bytes[16]; } uuid_t;

typedef struct {
    int x, y;
    uint16_t accent; // RGB565
    bool has_image;
    uuid_t image, listing;
    int rev;
    char title[WALL_TITLE];
} tile_t;

typedef struct {
    int cx, cy, version;
    uint32_t used; // the last picture it was in
    int count, room;
    tile_t *tiles;
    uint16_t at[GRID_CHUNK * GRID_CHUNK]; // 1 + where in `tiles`, or 0
} chunk_t;

typedef struct {
    bounds_t bounds;
    chunk_t *chunks[WALL_CHUNKS];
    uint32_t drawn; // pictures so far
} wall_t;

typedef struct {
    const uint16_t *pixels; // NULL if there is none
    int side;
} picture_t;

// The best picture there is of an image, which need not have `side` pixels.
typedef picture_t (*wall_find_t)(const uuid_t *image, int side);

bool uuid_read(const char *text, uuid_t *uuid);
void uuid_write(const uuid_t *uuid, char text[37]);

chunk_t *wall_chunk(const wall_t *wall, int cx, int cy); // NULL if it is not there
// An empty one in place of any before, for wall_add(). The one that was off the screen for longest makes room. NULL without memory.
chunk_t *wall_new_chunk(wall_t *wall, int cx, int cy, int version, int room);
void wall_add(chunk_t *chunk, const tile_t *tile); // ignored outside the chunk
void wall_drop(wall_t *wall, int cx, int cy);
void wall_free(wall_t *wall);
const tile_t *wall_tile(const wall_t *wall, tile_at_t at); // NULL if it is empty

// Pixels for each tile at a level of zoom, 0 the smallest. Levels where the wall would repeat are left out by wall_level_min().
int wall_scale(int level);
int wall_level_min(const bounds_t *bounds);
int wall_picture_side(int scale); // of the picture in a tile, or 0 if tiles are too small for one

// "#3B82F6". Grey if it is something else.
uint16_t wall_colour(const char *text);
void wall_round(uint16_t *pixels, int side, int radius); // black corners

void wall_draw(wall_t *wall, camera_t camera, wall_find_t find, uint16_t *screen);
