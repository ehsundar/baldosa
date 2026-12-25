// The wall's maths, the same as every other client's: tiles/docs/grid-and-rendering.md. Held to tiles/contracts/grid_vectors.json,
// bit for bit, so keep the order of operations.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define GRID_CHUNK 32 // tiles on each side

typedef struct { int min_x, max_x, min_y, max_y; } bounds_t; // inclusive
typedef struct { double x, y, scale; } camera_t; // the middle of the screen in tiles, and pixels for each tile
typedef struct { double width, height; } viewport_t;
typedef struct { int64_t x0, y0, x1, y1; } range_t; // inclusive, and not wrapped
typedef struct { int x, y; } tile_at_t;

int grid_wrap(int64_t value, int min, int size);
tile_at_t grid_canonical(const bounds_t *bounds, int64_t x, int64_t y);
int grid_chunk_of(int v); // of one coordinate

range_t grid_visible(camera_t camera, viewport_t viewport);
void grid_to_world(camera_t camera, viewport_t viewport, double screen_x, double screen_y, double *x, double *y);
camera_t grid_recentre(camera_t camera, const bounds_t *bounds); // into the bounds
double grid_scale_min(viewport_t viewport, const bounds_t *bounds, double floor_px); // the whole wall once
