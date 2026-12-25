#include "wall.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>

#define EMPTY      0x18C3 // the colour of cards, UI_SURFACE
#define UNKNOWN    0x4A49
#define RADIUS_MAX 24
#define CELLS_MAX  (WALL_SIZE / 7 + 2) // on one side of the screen

static const int scales[WALL_LEVELS] = {8, 15, 30, 60, 120, 240};
static const viewport_t viewport = {WALL_SIZE, WALL_SIZE};

// ---- Ids ----

static int digit(char c) { return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1; }

bool uuid_read(const char *text, uuid_t *uuid)
{
    int digits = 0;
    if (strlen(text) != 36) {
        return false;
    }
    for (int i = 0; i < 36; i++) {
        if (i == 8 || i == 13 || i == 18 || i == 23) {
            if (text[i] != '-') {
                return false;
            }
            continue;
        }
        int value = digit(text[i]);
        if (value < 0) {
            return false;
        }
        uint8_t *byte = &uuid->bytes[digits++ / 2];
        *byte = *byte << 4 | value;
    }
    return true;
}

void uuid_write(const uuid_t *uuid, char text[37])
{
    char *to = text;
    for (int i = 0; i < 16; i++) {
        if (i == 4 || i == 6 || i == 8 || i == 10) {
            *to++ = '-';
        }
        *to++ = "0123456789abcdef"[uuid->bytes[i] >> 4];
        *to++ = "0123456789abcdef"[uuid->bytes[i] & 15];
    }
    *to = '\0';
}

// ---- Chunks ----

static void free_chunk(chunk_t **chunk)
{
    if (*chunk) {
        free((*chunk)->tiles);
        free(*chunk);
        *chunk = NULL;
    }
}

static chunk_t **find_slot(const wall_t *wall, int cx, int cy)
{
    for (int i = 0; i < WALL_CHUNKS; i++) {
        const chunk_t *chunk = wall->chunks[i];
        if (chunk && chunk->cx == cx && chunk->cy == cy) {
            return (chunk_t **)&wall->chunks[i];
        }
    }
    return NULL;
}

chunk_t *wall_chunk(const wall_t *wall, int cx, int cy)
{
    chunk_t **slot = find_slot(wall, cx, cy);
    return slot ? *slot : NULL;
}

chunk_t *wall_new_chunk(wall_t *wall, int cx, int cy, int version, int room)
{
    chunk_t *chunk = calloc(1, sizeof(*chunk));
    tile_t *tiles = calloc(room > 0 ? room : 1, sizeof(*tiles));
    if (chunk == NULL || tiles == NULL) {
        free(chunk);
        free(tiles);
        return NULL;
    }
    *chunk = (chunk_t){.cx = cx, .cy = cy, .version = version, .used = wall->drawn, .room = room, .tiles = tiles};
    chunk_t **slot = find_slot(wall, cx, cy);
    for (int i = 0; !slot && i < WALL_CHUNKS; i++) {
        slot = wall->chunks[i] ? NULL : &wall->chunks[i];
    }
    if (slot == NULL) {
        slot = &wall->chunks[0];
        for (int i = 1; i < WALL_CHUNKS; i++) {
            slot = wall->chunks[i]->used < (*slot)->used ? &wall->chunks[i] : slot;
        }
    }
    free_chunk(slot);
    return *slot = chunk;
}

void wall_add(chunk_t *chunk, const tile_t *tile)
{
    if (chunk->count < chunk->room && grid_chunk_of(tile->x) == chunk->cx && grid_chunk_of(tile->y) == chunk->cy) {
        chunk->tiles[chunk->count++] = *tile;
        chunk->at[(tile->y - chunk->cy * GRID_CHUNK) * GRID_CHUNK + tile->x - chunk->cx * GRID_CHUNK] = chunk->count;
    }
}

void wall_drop(wall_t *wall, int cx, int cy)
{
    chunk_t **slot = find_slot(wall, cx, cy);
    if (slot) {
        free_chunk(slot);
    }
}

void wall_free(wall_t *wall)
{
    for (int i = 0; i < WALL_CHUNKS; i++) {
        free_chunk(&wall->chunks[i]);
    }
}

static const tile_t *tile_in(const chunk_t *chunk, tile_at_t at)
{
    int index = chunk ? chunk->at[(at.y - chunk->cy * GRID_CHUNK) * GRID_CHUNK + at.x - chunk->cx * GRID_CHUNK] : 0;
    return index ? &chunk->tiles[index - 1] : NULL;
}

const tile_t *wall_tile(const wall_t *wall, tile_at_t at)
{
    return tile_in(wall_chunk(wall, grid_chunk_of(at.x), grid_chunk_of(at.y)), at);
}

// ---- Zoom ----

int wall_scale(int level) { return scales[level]; }

int wall_level_min(const bounds_t *bounds)
{
    double min = grid_scale_min(viewport, bounds, scales[0]);
    int level = 0;
    while (level < WALL_LEVELS - 1 && scales[level] < min) {
        level++;
    }
    return level;
}

// Black between two tiles
static int gap_at(double scale) { return scale < 12 ? 0 : scale < 24 ? 1 : scale < 90 ? 2 : scale < 180 ? 4 : 6; }

int wall_picture_side(int scale) { return scale < 24 ? 0 : scale - gap_at(scale); }

// ---- Drawing ----

uint16_t wall_colour(const char *text)
{
    unsigned rgb = 0;
    if (text[0] != '#' || strlen(text) != 7) {
        return UNKNOWN;
    }
    for (int i = 1; i < 7; i++) {
        int value = digit(text[i] >= 'A' && text[i] <= 'F' ? text[i] + 32 : text[i]);
        if (value < 0) {
            return UNKNOWN;
        }
        rgb = rgb << 4 | value;
    }
    return (rgb >> 8 & 0xF800) | (rgb >> 5 & 0x07E0) | (rgb >> 3 & 0x1F);
}

// `part` of 32, on black
static uint16_t dim(uint16_t colour, int part)
{
    unsigned spread = (colour | (unsigned)colour << 16) & 0x07E0F81F;
    spread = spread * part >> 5 & 0x07E0F81F;
    return spread | spread >> 16;
}

typedef struct {
    int radius;
    struct { uint8_t skip, part; } rows[RADIUS_MAX]; // pixels left black at both ends, and how much of the next one is seen
} corner_t;

static corner_t make_corner(int radius)
{
    corner_t corner = {.radius = radius < RADIUS_MAX ? radius : RADIUS_MAX};
    for (int row = 0; row < corner.radius; row++) {
        float r = corner.radius, up = r - row - 0.5f, cut = r - sqrtf(r * r - up * up);
        corner.rows[row].skip = (int)cut;
        corner.rows[row].part = (int)((1 - (cut - (int)cut)) * 32);
    }
    return corner;
}

static void get_cut(const corner_t *corner, int row, int height, int *skip, int *part)
{
    int end = row < height - 1 - row ? row : height - 1 - row;
    *skip = end < corner->radius ? corner->rows[end].skip : 0;
    *part = end < corner->radius ? corner->rows[end].part : 32;
}

void wall_round(uint16_t *pixels, int side, int radius)
{
    corner_t corner = make_corner(radius);
    for (int y = 0; y < side; y++) {
        int skip, part;
        uint16_t *row = pixels + y * side;
        get_cut(&corner, y, side, &skip, &part);
        for (int x = 0; x < skip; x++) {
            row[x] = row[side - 1 - x] = 0;
        }
        row[skip] = dim(row[skip], part);
        row[side - 1 - skip] = dim(row[side - 1 - skip], part);
    }
}

// The square from `left`, `top` with `side` pixels, or what of it is on the screen
static void draw_tile(uint16_t *screen, int left, int top, int side, uint16_t colour, picture_t picture, const corner_t *corner)
{
    int from_y = top < 0 ? -top : 0, to_y = top + side > WALL_SIZE ? WALL_SIZE - top : side;
    int step = picture.pixels ? (picture.side << 16) / side : 0;
    for (int y = from_y; y < to_y; y++) {
        int skip, part;
        get_cut(corner, y, side, &skip, &part);
        int first = left + skip < 0 ? -left : skip, end = left + side - skip > WALL_SIZE ? WALL_SIZE - left : side - skip;
        uint16_t *row = screen + (top + y) * WALL_SIZE + left;
        if (first >= end) {
            continue;
        }
        if (picture.pixels && picture.side == side) {
            memcpy(row + first, picture.pixels + y * side + first, (end - first) * sizeof(*row));
        } else if (picture.pixels) {
            const uint16_t *source = picture.pixels + (y * step >> 16) * picture.side;
            for (int x = first, at = first * step; x < end; x++, at += step) {
                row[x] = source[at >> 16];
            }
        } else {
            for (int x = first; x < end; x++) {
                row[x] = colour;
            }
        }
        if (part < 32 && first == skip) {
            row[skip] = dim(row[skip], part);
        }
        if (part < 32 && end == side - skip) {
            row[end - 1] = dim(row[end - 1], part);
        }
    }
}

static int to_pixel(int64_t edge, double middle, double scale) { return (int)floor((edge - middle) * scale + 0.5) + WALL_SIZE / 2; }

void wall_draw(wall_t *wall, camera_t camera, wall_find_t find, uint16_t *screen)
{
    range_t seen = grid_visible(camera, viewport);
    int columns = seen.x1 - seen.x0 + 1, rows = seen.y1 - seen.y0 + 1;
    int gap = gap_at(camera.scale), left[CELLS_MAX + 1], x[CELLS_MAX];
    columns = columns < CELLS_MAX ? columns : CELLS_MAX;
    rows = rows < CELLS_MAX ? rows : CELLS_MAX;
    for (int i = 0; i <= columns; i++) {
        left[i] = to_pixel(seen.x0 + i, camera.x, camera.scale);
    }
    for (int i = 0; i < columns; i++) {
        x[i] = grid_canonical(&wall->bounds, seen.x0 + i, 0).x;
    }
    float radius = camera.scale < 24 ? 0 : camera.scale / 10;
    corner_t corner = make_corner((int)radius);
    memset(screen, 0, WALL_SIZE * WALL_SIZE * sizeof(*screen));
    wall->drawn++;
    for (int j = 0; j < rows; j++) {
        int top = to_pixel(seen.y0 + j, camera.y, camera.scale);
        int y = grid_canonical(&wall->bounds, 0, seen.y0 + j).y;
        chunk_t *chunk = NULL;
        for (int i = 0, cx = 0; i < columns; i++) {
            if (i == 0 || grid_chunk_of(x[i]) != cx) {
                cx = grid_chunk_of(x[i]);
                chunk = wall_chunk(wall, cx, grid_chunk_of(y));
                if (chunk) {
                    chunk->used = wall->drawn;
                }
            }
            const tile_t *tile = tile_in(chunk, (tile_at_t){x[i], y});
            int side = left[i + 1] - left[i] - gap; // while zooming, some are a pixel wider than others
            picture_t picture = {0};
            if (tile && tile->has_image && camera.scale >= 24) {
                picture = find(&tile->image, side);
            }
            draw_tile(screen, left[i] + gap / 2, top + gap / 2, side, tile ? tile->accent : EMPTY, picture, &corner);
        }
    }
}
