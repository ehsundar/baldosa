// Baldosa's wall of tiles: drag to look around, + and - to zoom, tap a tile to see what it is about. It reads what every
// client reads, the public files that the server writes when something changes (tiles/docs/published-content.md). wall.c
// draws, this file loads and moves.
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "box.h"
#include "pictures.h"
#include "tile_page.h"
#include "wall.h"

#define TICK_MS      15
#define ZOOM_MS      220
#define DRAG_PX      12 // less is a tap
#define GLIDE_MS     300 // until a third of the speed is left
#define TAP_LEVEL    3  // from here on, tiles are large enough to be hit. Before, a tap goes there
#define ASKS         2  // at the same time, so that one waits while the other loads
#define LOOK_MS      50 // between two looks at what is missing
#define RETRY_MS     15000
#define FRESH_MS     60000  // the wall is asked for again after this, with power from USB
#define FRESH_BATTERY_MS 300000
#define HINT_MS      5000
#define KEEP_TILES   400 // chunks with more are not kept in a file, because writing it stops everything
#define WORLD_FILE   "world.json"
#define SCHEMA       1
#define WORLD_MAX    (1 << 20) // tiles on one side, against nonsense

typedef struct {
    bool busy;
    bool is_chunk, is_picture; // neither for world.json
    int cx, cy, version;
    uuid_t image;
    int side;
} ask_t;

typedef struct { double x, y; int32_t level; } place_t;

static wall_t wall;
static box_values_t *world; // NULL until it was read
static char *world_text;    // the same, to notice changes
static ask_t asks[ASKS];
static uint32_t world_asked_at, wait_since, looked_at;
static bool world_is_due = true, waiting;
static int world_status = -1; // of the last answer

static uint16_t *screen_pixels;
static lv_image_dsc_t screen_image;
static lv_obj_t *root, *picture, *message, *hint;
static bool dirty = true;

static camera_t camera = {.scale = 60};
static int level = TAP_LEVEL;
static camera_t zoom_from, zoom_to;
static bool zooming, dragged, minus_down;
static uint32_t zoomed_at, ticked_at, moved_at;
static lv_point_t finger, pressed;
static float speed_x, speed_y; // pixels in a millisecond
static uint32_t draws, draw_ms;

// ---- Reading what the server has written ----

static bool read_world(const box_values_t *values)
{
    const box_values_t *b = box_get_values(values, "bounds");
    bounds_t bounds = {box_get_int(b, "min_x", 1), box_get_int(b, "max_x", -1), box_get_int(b, "min_y", 1), box_get_int(b, "max_y", -1)};
    if (box_get_int(values, "schema", 0) != SCHEMA || bounds.min_x > 0 || bounds.max_x < 0 || bounds.min_y > 0 || bounds.max_y < 0
        || bounds.min_x < -WORLD_MAX || bounds.max_x > WORLD_MAX || bounds.min_y < -WORLD_MAX || bounds.max_y > WORLD_MAX) {
        return false;
    }
    wall.bounds = bounds;
    level = LV_MAX(level, wall_level_min(&bounds));
    if (!zooming) {
        camera.scale = wall_scale(level);
        camera = grid_recentre(camera, &bounds);
    }
    dirty = true;
    return true;
}

// Takes `text` over
static bool take_world(char *text)
{
    box_values_t *values = text ? box_values_read(text) : NULL;
    if (values == NULL || !read_world(values)) {
        box_values_free(values);
        free(text);
        return false;
    }
    box_values_free(world);
    free(world_text);
    world = values;
    world_text = text;
    return true;
}

static void read_chunk(const box_values_t *values, int cx, int cy, int version)
{
    const box_values_t *tiles = box_get_int(values, "schema", 0) == SCHEMA ? box_get_values(values, "tiles") : NULL;
    int room = 0;
    for (const box_values_t *item = box_get_first(tiles); item; item = box_get_next(item)) {
        room++;
    }
    chunk_t *chunk = wall_new_chunk(&wall, cx, cy, version, LV_MIN(room, GRID_CHUNK * GRID_CHUNK));
    for (const box_values_t *item = box_get_first(tiles); chunk && item; item = box_get_next(item)) {
        tile_t tile = {
            .x = box_get_int(item, "x", 0), .y = box_get_int(item, "y", 0), .rev = box_get_int(item, "rev", 0),
            .accent = wall_colour(box_get_text(item, "accent")),
        };
        tile.has_image = uuid_read(box_get_text(item, "image"), &tile.image);
        uuid_read(box_get_text(item, "listing"), &tile.listing);
        const char *title = box_get_text(item, "title");
        size_t length = strlcpy(tile.title, title, sizeof(tile.title));
        for (size_t end = sizeof(tile.title) - 1; length > end && end > 0; end--) { // not half a letter
            if ((title[end] & 0xC0) != 0x80) {
                tile.title[end] = '\0';
                break;
            }
        }
        wall_add(chunk, &tile);
    }
    dirty = true;
}

static void name_chunk(char *name, size_t size, int cx, int cy) { snprintf(name, size, "chunks/%d_%d.json", cx, cy); }

static bool load_chunk(int cx, int cy)
{
    char name[48];
    name_chunk(name, sizeof(name), cx, cy);
    char *text = box_file_load(name, NULL);
    box_values_t *values = text ? box_values_read(text) : NULL;
    free(text);
    if (values) {
        read_chunk(values, cx, cy, box_get_int(values, "version", 0));
    }
    box_values_free(values);
    return values != NULL;
}

// ---- Asking for it ----

static void show_message(void)
{
    lv_obj_set_hidden(message, world != NULL);
    lv_label_set_text(message, world_status < 0    ? "Looking for the wall"
                               : world_status == 0 ? "The wall cannot be reached.\nIs there Wi-Fi?"
                                                   : "There is no wall here yet.");
}

static void finish(ask_t *ask, int status)
{
    ask->busy = false;
    if (status == 0) {
        waiting = true;
        wait_since = lv_tick_get();
    }
}

static void on_world(int status, const box_values_t *answer, void *user_data)
{
    finish(user_data, status);
    world_status = status;
    char *text = status == 200 && answer ? box_values_write(answer) : NULL;
    if (text && world_text && strcmp(text, world_text) == 0) {
        free(text);
    } else if (take_world(text)) {
        box_file_save(WORLD_FILE, world_text, strlen(world_text));
    }
    show_message();
}

static void on_chunk(int status, const box_values_t *answer, void *user_data)
{
    ask_t *ask = user_data;
    finish(ask, status);
    if (status == 200) {
        read_chunk(answer, ask->cx, ask->cy, ask->version);
        chunk_t *chunk = wall_chunk(&wall, ask->cx, ask->cy);
        char *text = chunk && chunk->count > 0 && chunk->count <= KEEP_TILES ? box_values_write(answer) : NULL;
        if (text) {
            char name[48];
            name_chunk(name, sizeof(name), ask->cx, ask->cy);
            box_file_save(name, text, strlen(text));
            free(text);
        }
    } else if (status != 0) { // there is a newer one by now, so ask which, but not at once
        world_is_due = waiting = true;
        wait_since = lv_tick_get();
    }
}

static void on_picture(int status, uint16_t *pixels, void *user_data)
{
    ask_t *ask = user_data;
    finish(ask, status);
    if (status != 0) {
        pictures_add(&ask->image, ask->side, pixels);
        dirty = true;
    }
}

static bool is_asked(const ask_t *what)
{
    for (int i = 0; i < ASKS; i++) {
        const ask_t *ask = &asks[i];
        if (ask->busy && ask->is_chunk == what->is_chunk && ask->is_picture == what->is_picture && ask->cx == what->cx && ask->cy == what->cy
            && ask->side == what->side && memcmp(&ask->image, &what->image, sizeof(uuid_t)) == 0) {
            return true;
        }
    }
    return false;
}

static void ask_for(ask_t what)
{
    ask_t *ask = NULL;
    for (int i = 0; i < ASKS; i++) {
        ask = asks[i].busy ? ask : &asks[i];
    }
    if (ask == NULL || is_asked(&what)) {
        return;
    }
    char path[96], id[37];
    *ask = what;
    if (what.is_chunk) {
        snprintf(path, sizeof(path), "tiles/c/%d_%d/v%d.json", what.cx, what.cy, what.version);
        ask->busy = box_public_ask(path, on_chunk, ask);
    } else if (what.is_picture) {
        uuid_write(&what.image, id);
        snprintf(path, sizeof(path), "tiles/i/%s/%d.webp", id, what.side <= 64 ? 64 : 256);
        ask->busy = box_public_picture(path, what.side, on_picture, ask);
    } else {
        ask->busy = box_public_ask("tiles/world.json", on_world, ask);
    }
}

static bool is_free(void)
{
    for (int i = 0; i < ASKS; i++) {
        if (!asks[i].busy) {
            return true;
        }
    }
    return false;
}

// Chunks on the screen. False if one is still to be asked for.
static bool look_for_chunks(range_t seen)
{
    int last_cy = INT32_MIN;
    for (int64_t y = seen.y0; y <= seen.y1; y++) {
        int cy = grid_chunk_of(grid_canonical(&wall.bounds, 0, y).y), last_cx = INT32_MIN;
        if (cy == last_cy) {
            continue;
        }
        last_cy = cy;
        for (int64_t x = seen.x0; x <= seen.x1; x++) {
            int cx = grid_chunk_of(grid_canonical(&wall.bounds, x, 0).x);
            if (cx == last_cx) {
                continue;
            }
            last_cx = cx;
            char key[32];
            snprintf(key, sizeof(key), "%d,%d", cx, cy);
            int version = box_get_int(box_get_values(world, "chunks"), key, 0);
            chunk_t *chunk = wall_chunk(&wall, cx, cy);
            ask_t ask = {.is_chunk = true, .cx = cx, .cy = cy, .version = version};
            if (version == 0) {
                if (chunk) {
                    wall_drop(&wall, cx, cy);
                    dirty = true;
                }
                continue;
            }
            if (is_asked(&ask)) {
                continue;
            }
            if (chunk == NULL && load_chunk(cx, cy)) {
                chunk = wall_chunk(&wall, cx, cy);
            }
            if (chunk == NULL || chunk->version != version) {
                ask_for(ask);
                return false;
            }
        }
    }
    return true;
}

// The missing picture that is closest to the middle
static void look_for_pictures(range_t seen, camera_t at)
{
    ask_t best = {.is_picture = true, .side = wall_picture_side(wall_scale(level))};
    double nearest = INFINITY;
    for (int64_t y = seen.y0; best.side && y <= seen.y1; y++) {
        for (int64_t x = seen.x0; x <= seen.x1; x++) {
            const tile_t *tile = wall_tile(&wall, grid_canonical(&wall.bounds, x, y));
            float dx = x + 0.5 - at.x, dy = y + 0.5 - at.y, distance = dx * dx + dy * dy;
            if (tile && tile->has_image && distance < nearest && !pictures_has(&tile->image, best.side)) {
                ask_t ask = {.is_picture = true, .side = best.side, .image = tile->image};
                if (!is_asked(&ask)) {
                    best = ask;
                    nearest = distance;
                }
            }
        }
    }
    if (nearest < INFINITY) {
        ask_for(best);
    }
}

static void look_for_missing(void)
{
    uint32_t fresh = box_power_is_external() ? FRESH_MS : FRESH_BATTERY_MS;
    waiting = waiting && lv_tick_elaps(wait_since) < RETRY_MS;
    if (waiting || !is_free()) {
        return;
    }
    if (world_is_due || lv_tick_elaps(world_asked_at) > fresh) {
        world_is_due = false;
        world_asked_at = lv_tick_get();
        ask_for((ask_t){0});
        return;
    }
    if (world == NULL) {
        world_is_due = !asks[0].busy && !asks[1].busy; // the last time was in vain
        return;
    }
    camera_t at = zooming ? zoom_to : camera;
    range_t seen = grid_visible(at, (viewport_t){WALL_SIZE, WALL_SIZE});
    if (look_for_chunks(seen)) {
        look_for_pictures(seen, at);
    }
}

// ---- Moving ----

static void zoom(int to, double x, double y)
{
    to = LV_CLAMP(wall_level_min(&wall.bounds), to, WALL_LEVELS - 1);
    if (world == NULL || zooming || (to == level && x == camera.x && y == camera.y)) {
        return;
    }
    level = to;
    speed_x = speed_y = 0;
    zoom_from = camera;
    zoom_to = (camera_t){x, y, wall_scale(to)};
    zoomed_at = lv_tick_get();
    zooming = true;
}

static void step_zoom(void)
{
    float part = LV_MIN(lv_tick_elaps(zoomed_at) / (float)ZOOM_MS, 1);
    float eased = part * part * (3 - 2 * part);
    camera.x = zoom_from.x + (zoom_to.x - zoom_from.x) * eased;
    camera.y = zoom_from.y + (zoom_to.y - zoom_from.y) * eased;
    camera.scale = zoom_from.scale * powf(zoom_to.scale / zoom_from.scale, eased);
    if (part >= 1) {
        camera = grid_recentre(zoom_to, &wall.bounds);
        zooming = false;
    }
    dirty = true;
}

static void move(float dx, float dy)
{
    camera.x -= dx / camera.scale;
    camera.y -= dy / camera.scale;
    camera = grid_recentre(camera, &wall.bounds);
    dirty = true;
}

static void on_touch(lv_event_t *event)
{
    lv_event_code_t code = lv_event_get_code(event);
    if (lv_indev_active() == NULL) {
        return;
    }
    lv_point_t now;
    lv_indev_get_point(lv_indev_active(), &now);
    if (code == LV_EVENT_PRESSED) {
        pressed = finger = now;
        dragged = speed_x != 0 || speed_y != 0; // the touch that stops the wall opens nothing
        speed_x = speed_y = 0;
        moved_at = lv_tick_get();
    } else if (code == LV_EVENT_PRESSING && world) {
        dragged = dragged || LV_ABS(now.x - pressed.x) > DRAG_PX || LV_ABS(now.y - pressed.y) > DRAG_PX;
        int dx = now.x - finger.x, dy = now.y - finger.y;
        if (dragged && !zooming && (dx || dy)) {
            float ms = LV_MAX(lv_tick_elaps(moved_at), 1);
            speed_x = speed_x * 0.4f + dx / ms * 0.6f;
            speed_y = speed_y * 0.4f + dy / ms * 0.6f;
            moved_at = lv_tick_get();
            move(dx, dy);
            finger = now;
        }
    } else if (code == LV_EVENT_RELEASED || code == LV_EVENT_PRESS_LOST) {
        if (!dragged || lv_tick_elaps(moved_at) > 60) { // it was held still at the end
            speed_x = speed_y = 0;
        }
    } else if (code == LV_EVENT_CLICKED && world && !dragged && !zooming) {
        double x, y;
        grid_to_world(camera, (viewport_t){WALL_SIZE, WALL_SIZE}, now.x, now.y, &x, &y);
        if (level < TAP_LEVEL) {
            zoom(TAP_LEVEL, x, y);
            return;
        }
        tile_at_t at = grid_canonical(&wall.bounds, floor(x), floor(y));
        tile_page_open(at, wall_tile(&wall, at));
    }
}

static void glide(uint32_t ms)
{
    if (lv_indev_get_state(lv_indev_get_next(NULL)) == LV_INDEV_STATE_PRESSED || (speed_x == 0 && speed_y == 0)) {
        return;
    }
    move(speed_x * ms, speed_y * ms);
    float left = expf(-(float)ms / GLIDE_MS);
    speed_x *= left;
    speed_y *= left;
    if (fabsf(speed_x) + fabsf(speed_y) < 0.03f) {
        speed_x = speed_y = 0;
    }
}

static void press_key(int step)
{
    if (lv_screen_active() != root) { // what a tile is about: scroll, as everywhere else
        lv_obj_t *content = lv_obj_get_child(lv_screen_active(), 0);
        if (content) {
            lv_obj_scroll_by_bounded(content, 0, step * 240, LV_ANIM_ON);
        }
        return;
    }
    zoom(level + step, camera.x, camera.y);
    if (hint) {
        lv_obj_delete(hint);
        hint = NULL;
        box_store_set_int("zoomed", 1);
    }
}

static void on_plus(void) { press_key(1); }

// ---- The app ----

static void on_tick(lv_timer_t *timer)
{
    uint32_t ms = LV_MIN(lv_tick_elaps(ticked_at), 50);
    ticked_at = lv_tick_get();
    if (!box_screen_is_on()) {
        minus_down = true; // the press that switches it on does nothing else
        return;
    }
    bool down = box_key_is_down(BOX_KEY_MINUS);
    if (down && !minus_down) {
        press_key(-1);
    }
    minus_down = down;
    if (lv_screen_active() == root) {
        if (zooming) {
            step_zoom();
        } else {
            glide(ms);
        }
        if (dirty && world) {
            dirty = false;
            uint32_t start = lv_tick_get();
            wall_draw(&wall, camera, pictures_find, screen_pixels);
            draw_ms += lv_tick_elaps(start);
            draws++;
            lv_obj_invalidate(picture);
        }
    }
    if (lv_tick_elaps(looked_at) > LOOK_MS) {
        looked_at = lv_tick_get();
        look_for_missing();
    }
}

static void on_event(box_event_t event)
{
    if (event == BOX_EVENT_ONLINE) {
        waiting = false;
    }
}

static void on_hint_over(lv_timer_t *timer)
{
    if (hint) {
        lv_obj_delete(hint);
        hint = NULL;
    }
}

static void add_hint(void)
{
    hint = ui_box(root);
    lv_obj_set_size(hint, LV_SIZE_CONTENT, LV_SIZE_CONTENT);
    lv_obj_set_style_bg_color(hint, UI_SURFACE_2, 0);
    lv_obj_set_style_bg_opa(hint, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(hint, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_pad_hor(hint, UI_MARGIN, 0);
    lv_obj_set_style_pad_ver(hint, UI_GAP_S, 0);
    lv_obj_set_clickable(hint, false);
    ui_text(hint, &ui_font_body, UI_TEXT, "+ and - to zoom");
    lv_obj_align(hint, LV_ALIGN_BOTTOM_MID, 0, -2 * UI_MARGIN);
    lv_timer_set_repeat_count(lv_timer_create(on_hint_over, HINT_MS, NULL), 1);
}

static void on_root_deleted(lv_event_t *event)
{
    if (lv_event_get_target(event) == root && world) {
        place_t place = {camera.x, camera.y, level};
        box_store_set_blob("place", &place, sizeof(place));
    }
}

static void on_close(void)
{
    wall_free(&wall);
    pictures_free();
    box_values_free(world);
    free(world_text);
    free(screen_pixels);
}

// For testing: ./dev send "wall" and "wall 3 -4 5", which goes to a tile at a level of zoom
static void on_command(const char *args)
{
    int x, y, to;
    if (sscanf(args, "%d %d %d", &x, &y, &to) == 3 && !zooming) {
        zoom(to, x + 0.5, y + 0.5);
    }
    int tiles = 0;
    for (int i = 0; i < WALL_CHUNKS; i++) {
        tiles += wall.chunks[i] ? wall.chunks[i]->count : 0;
    }
    printf("at %.2f, %.2f with %.0f px, %d tiles, %d KB of pictures, %u draws of %u ms, asking for %d, world status %d\n", camera.x, camera.y,
           camera.scale, tiles, pictures_kb(), (unsigned)draws, (unsigned)(draw_ms / LV_MAX(draws, 1)), asks[0].busy + asks[1].busy, world_status);
    draws = draw_ms = 0;
}

void app_main(void)
{
    size_t size = WALL_SIZE * WALL_SIZE * sizeof(uint16_t);
    root = ui_screen();
    screen_pixels = calloc(1, size);
    box_close_set(on_close);
    if (screen_pixels == NULL) {
        ui_nav_root(root);
        ui_alert("Not enough memory", "Restart the device and try again.");
        return;
    }
    place_t place;
    if (box_store_get_blob("place", &place, sizeof(place)) && place.level >= 0 && place.level < WALL_LEVELS && isfinite(place.x) && isfinite(place.y)) {
        level = place.level;
        camera = (camera_t){place.x, place.y, wall_scale(level)};
    }
    screen_image = (lv_image_dsc_t){
        .header = {.magic = LV_IMAGE_HEADER_MAGIC, .cf = LV_COLOR_FORMAT_RGB565, .w = WALL_SIZE, .h = WALL_SIZE, .stride = WALL_SIZE * 2},
        .data_size = size,
        .data = (const uint8_t *)screen_pixels,
    };
    picture = lv_image_create(root);
    lv_image_set_src(picture, &screen_image);
    message = ui_text(root, &ui_font_body, UI_TEXT_2, "");
    lv_obj_set_style_text_align(message, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(message, LV_ALIGN_CENTER, 0, 0);
    if (!box_store_get_int("zoomed", 0)) {
        add_hint();
    }
    lv_obj_set_clickable(root, true);
    lv_obj_add_event_cb(root, on_touch, LV_EVENT_ALL, NULL);
    lv_obj_add_event_cb(root, on_root_deleted, LV_EVENT_DELETE, NULL);
    take_world(box_file_load(WORLD_FILE, NULL));
    show_message();
    box_key_set(on_plus, NULL);
    box_event_set(on_event);
    box_console_add("wall", on_command);
    lv_timer_create(on_tick, TICK_MS, NULL);
    ui_nav_root(root);
}
