#include "grid.h"

#include <math.h>

int grid_wrap(int64_t value, int min, int size)
{
    return (int)(min + ((value - min) % size + size) % size);
}

tile_at_t grid_canonical(const bounds_t *bounds, int64_t x, int64_t y)
{
    return (tile_at_t){
        grid_wrap(x, bounds->min_x, bounds->max_x - bounds->min_x + 1),
        grid_wrap(y, bounds->min_y, bounds->max_y - bounds->min_y + 1),
    };
}

int grid_chunk_of(int v) { return v >= 0 ? v / GRID_CHUNK : -((-(int64_t)v + GRID_CHUNK - 1) / GRID_CHUNK); }

range_t grid_visible(camera_t camera, viewport_t viewport)
{
    double half_w = viewport.width / (2 * camera.scale), half_h = viewport.height / (2 * camera.scale);
    return (range_t){
        (int64_t)floor(camera.x - half_w), (int64_t)floor(camera.y - half_h),
        (int64_t)ceil(camera.x + half_w) - 1, (int64_t)ceil(camera.y + half_h) - 1,
    };
}

void grid_to_world(camera_t camera, viewport_t viewport, double screen_x, double screen_y, double *x, double *y)
{
    *x = camera.x + (screen_x - viewport.width / 2) / camera.scale;
    *y = camera.y + (screen_y - viewport.height / 2) / camera.scale;
}

camera_t grid_recentre(camera_t camera, const bounds_t *bounds)
{
    double w = bounds->max_x - bounds->min_x + 1, h = bounds->max_y - bounds->min_y + 1;
    camera.x = camera.x - floor((camera.x - bounds->min_x) / w) * w;
    camera.y = camera.y - floor((camera.y - bounds->min_y) / h) * h;
    return camera;
}

double grid_scale_min(viewport_t viewport, const bounds_t *bounds, double floor_px)
{
    double w = bounds->max_x - bounds->min_x + 1, h = bounds->max_y - bounds->min_y + 1;
    return fmax(fmax(floor_px, viewport.width / w), viewport.height / h);
}
