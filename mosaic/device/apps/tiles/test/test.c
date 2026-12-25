// Run with ./dev test tiles
#include <stdio.h>
#include <stdlib.h>
#include "../main/grid.c"
#include "../main/pictures.c"
#include "../main/wall.c"
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations" // sprintf()
#include "../../../os/managed_components/espressif__cjson/cJSON/cJSON.c"
#pragma clang diagnostic pop

#define VECTORS "../../tiles/contracts/grid_vectors.json"
#define CHECK(condition) \
    do { if (!(condition)) { printf("line %d: %s\n", __LINE__, #condition); exit(1); } } while (0)

static uint16_t screen[WALL_SIZE * WALL_SIZE];
static uint16_t at(int x, int y) { return screen[y * WALL_SIZE + x]; }

// ---- The cases that every client has to pass ----

static const cJSON *get(const cJSON *item, const char *key)
{
    const cJSON *value = cJSON_GetObjectItemCaseSensitive(item, key);
    CHECK(value);
    return value;
}

static double num(const cJSON *item, const char *key) { return get(item, key)->valuedouble; }
static camera_t camera_of(const cJSON *item) { return (camera_t){num(item, "x"), num(item, "y"), num(item, "scale")}; }
static viewport_t viewport_of(const cJSON *item) { return (viewport_t){num(item, "width"), num(item, "height")}; }

static bounds_t bounds_of(const cJSON *item)
{
    return (bounds_t){num(item, "min_x"), num(item, "max_x"), num(item, "min_y"), num(item, "max_y")};
}

static void test_vectors(void)
{
    FILE *file = fopen(VECTORS, "rb");
    CHECK(file);
    fseek(file, 0, SEEK_END);
    long size = ftell(file);
    rewind(file);
    char *text = calloc(1, size + 1);
    CHECK(fread(text, size, 1, file) == 1);
    fclose(file);
    cJSON *json = cJSON_Parse(text);
    free(text);
    const cJSON *cases = get(json, "cases"), *item;
    int count = 0;

#define EACH(group) \
    cJSON_ArrayForEach(item, get(cases, group)) \
        for (const cJSON *in = get(item, "input"), *out = get(item, "expected"); in; in = NULL, count++)

    EACH("wrap") { CHECK(grid_wrap(num(in, "v"), num(in, "min"), num(in, "size")) == out->valuedouble); }
    EACH("canonical") {
        bounds_t bounds = bounds_of(get(in, "bounds"));
        tile_at_t tile = grid_canonical(&bounds, num(in, "x"), num(in, "y"));
        CHECK(tile.x == num(out, "x") && tile.y == num(out, "y"));
    }
    EACH("chunk_of") {
        CHECK(grid_chunk_of(num(in, "x")) == num(out, "cx") && grid_chunk_of(num(in, "y")) == num(out, "cy"));
    }
    EACH("visible_tiles") {
        range_t range = grid_visible(camera_of(get(in, "camera")), viewport_of(get(in, "viewport")));
        const cJSON *tiles = get(out, "tiles");
        CHECK(range.x0 == num(tiles, "x0") && range.x1 == num(tiles, "x1"));
        CHECK(range.y0 == num(tiles, "y0") && range.y1 == num(tiles, "y1"));
    }
    EACH("hit_test") {
        double x, y;
        bounds_t bounds = bounds_of(get(in, "bounds"));
        grid_to_world(camera_of(get(in, "camera")), viewport_of(get(in, "viewport")), num(in, "screen_x"), num(in, "screen_y"), &x, &y);
        tile_at_t tile = grid_canonical(&bounds, floor(x), floor(y));
        CHECK(x == num(out, "world_x") && y == num(out, "world_y") && tile.x == num(out, "x") && tile.y == num(out, "y"));
    }
    EACH("camera_recentre") {
        bounds_t bounds = bounds_of(get(in, "bounds"));
        const cJSON *camera = get(out, "camera");
        camera_t result = grid_recentre(camera_of(get(in, "camera")), &bounds);
        CHECK(result.x == num(camera, "x") && result.y == num(camera, "y"));
    }
    EACH("zoom_limits") {
        bounds_t bounds = bounds_of(get(in, "bounds"));
        CHECK(grid_scale_min(viewport_of(get(in, "viewport")), &bounds, num(get(in, "params"), "zoom_out_floor_dp")) == num(out, "min"));
    }
    CHECK(count > 500);
    cJSON_Delete(json);
}

// ---- The wall ----

static picture_t no_picture(const uuid_t *image, int side)
{
    (void)image;
    (void)side;
    return (picture_t){0};
}

static void test_ids_and_colours(void)
{
    uuid_t id;
    char text[37];
    CHECK(uuid_read("01a2aa41-1b62-7598-aa42-3d7ee483188f", &id) && id.bytes[0] == 1 && id.bytes[15] == 0x8f);
    uuid_write(&id, text);
    CHECK(strcmp(text, "01a2aa41-1b62-7598-aa42-3d7ee483188f") == 0);
    CHECK(!uuid_read("../../../../../../../../../secret.js", &id) && !uuid_read("", &id));
    CHECK(wall_colour("#FF0000") == 0xF800 && wall_colour("#00ff00") == 0x07E0 && wall_colour("#0000FF") == 0x001F);
    CHECK(wall_colour("red") == UNKNOWN && wall_colour("#12345") == UNKNOWN);
    CHECK(dim(0xFFFF, 32) == 0xFFFF && dim(0xFFFF, 0) == 0 && dim(0xF800, 16) == 0x7800);
}

static void add(wall_t *wall, int x, int y, uint16_t accent)
{
    int cx = grid_chunk_of(x), cy = grid_chunk_of(y);
    chunk_t *chunk = wall_chunk(wall, cx, cy);
    chunk = chunk ? chunk : wall_new_chunk(wall, cx, cy, 1, 8);
    wall_add(chunk, &(tile_t){.x = x, .y = y, .accent = accent});
}

static void test_drawing(void)
{
    wall_t wall = {.bounds = {-8, 7, -8, 7}};
    CHECK(wall_scale(wall_level_min(&wall.bounds)) == 30); // the whole wall once
    CHECK(wall_scale(wall_level_min(&(bounds_t){-32, 31, -32, 31})) == 8);
    CHECK(wall_level_min(&(bounds_t){0, 0, 0, 0}) == WALL_LEVELS - 1);
    add(&wall, 0, 0, 0xF800);
    add(&wall, -8, 0, 0x07E0);
    CHECK(wall_tile(&wall, (tile_at_t){0, 0})->accent == 0xF800 && wall_tile(&wall, (tile_at_t){1, 0}) == NULL);

    // With (0, 0) in the middle at 60 pixels: its own is red, its neighbour empty, between them it is black
    wall_draw(&wall, (camera_t){0, 0, 60}, no_picture, screen);
    CHECK(at(270, 270) == 0xF800 && at(330, 270) == EMPTY && at(210, 270) == EMPTY);
    CHECK(at(299, 270) == 0 && at(300, 270) == 0 && at(301, 270) == EMPTY);
    CHECK(at(241, 241) == 0 && at(260, 241) == 0xF800); // a round corner
    // Past the edge comes the other edge
    wall_draw(&wall, (camera_t){8, 0, 60}, no_picture, screen);
    CHECK(at(270, 270) == 0x07E0);
    // Any place and any zoom stays inside the picture, which the sanitizer checks
    for (double scale = 8; scale <= 240; scale *= 1.07) {
        for (double place = -9; place < 9; place += 1.37) {
            wall_draw(&wall, (camera_t){place, -place * 1.7, scale}, no_picture, screen);
        }
    }
    // More chunks than there is room for: those that were just seen stay
    wall_draw(&wall, (camera_t){0, 0, 60}, no_picture, screen);
    for (int i = 0; i < WALL_CHUNKS * 2; i++) {
        wall_new_chunk(&wall, 100 + i, 0, 1, 0)->used = 0;
    }
    CHECK(wall_chunk(&wall, 0, 0) && wall_chunk(&wall, -1, 0) && !wall_chunk(&wall, 100, 0));
    wall_drop(&wall, 0, 0);
    CHECK(!wall_chunk(&wall, 0, 0));
    wall_free(&wall);
}

static uint16_t *paint(int side, uint16_t colour)
{
    uint16_t *pixels = malloc(side * side * 2);
    for (int i = 0; i < side * side; i++) {
        pixels[i] = colour;
    }
    return pixels;
}

static void test_pictures(void)
{
    uuid_t image = {.bytes = {1, [15] = 7}}, other = {.bytes = {2, [15] = 7}};
    wall_t wall = {.bounds = {-8, 7, -8, 7}};
    chunk_t *chunk = wall_new_chunk(&wall, 0, 0, 1, 1);
    wall_add(chunk, &(tile_t){.accent = 0xF800, .has_image = true, .image = image});
    pictures_add(&other, 58, NULL);
    CHECK(pictures_has(&other, 58) && !pictures_find(&other, 58).pixels);
    for (int level = 0; level < WALL_LEVELS; level++) {
        int side = wall_picture_side(wall_scale(level));
        camera_t camera = {0, 0, wall_scale(level)};
        wall_draw(&wall, camera, pictures_find, screen);
        if (side == 0) {
            CHECK(at(244, 244) == 0xF800);
            continue;
        }
        pictures_add(&image, side, paint(side, 0x001F + level * 32));
        CHECK(pictures_find(&image, side).side == side);
        wall_draw(&wall, camera, pictures_find, screen);
        CHECK(at(240 + side / 2, 240 + side / 2) == 0x001F + level * 32);
        camera.scale *= 0.93; // on the way to another level, scaled
        wall_draw(&wall, camera, pictures_find, screen);
        CHECK(at(240 + side / 2, 240 + side / 2) == 0x001F + level * 32);
    }
    for (int i = 0; i < 60; i++) { // they make room for each other
        pictures_add(&(uuid_t){.bytes = {9, i, [15] = i}}, 234, paint(234, i));
        pictures_find(&image, 58);
    }
    CHECK(pictures_kb() <= ROOM / 1024 && pictures_kb() > ROOM / 1024 - 220);
    CHECK(pictures_find(&image, 58).side == 58 && !pictures_has(&(uuid_t){.bytes = {9}}, 234));
    pictures_free();
    CHECK(pictures_kb() == 0);
    wall_free(&wall);

    uint16_t *pixels = paint(100, 0xFFFF);
    wall_round(pixels, 100, 20);
    CHECK(pixels[0] == 0 && pixels[99] == 0 && pixels[9999] == 0 && pixels[50] == 0xFFFF && pixels[50 * 100] == 0xFFFF);
    free(pixels);
}

int main(void)
{
    test_vectors();
    test_ids_and_colours();
    test_drawing();
    test_pictures();
    puts("tiles: all tests passed");
}
