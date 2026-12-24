#include "field.h"

#include <math.h>
#include <stdlib.h>
#include "art.h"

#define SIZES       3
#define SKY_LINES   8 // in one step
#define STARS       6 // that fly by
#define LIFE_W      (ART_SHIP_W / 4)
#define LIFE_H      (ART_SHIP_H / 4)
#define AREAS       (3 + GAME_ROCKS + GAME_SHOTS + GAME_BLASTS + STARS)
#define SPARKS      9

typedef struct {
    lv_image_dsc_t image;
    void *pixels;
} picture_t;

typedef struct {
    float x, y, speed;
} star_t;

static picture_t sky, ship, life, shot, flames[ART_FLAMES], rocks[SIZES][ART_TURNS];
static int step, sky_line; // of the preparation
static bool failed;

static const game_t *game;
static lv_obj_t *field;
static lv_area_t before[AREAS]; // where things were drawn last
static star_t stars[STARS];
static int flame, hud;
static float flame_for;

// ---- Pictures ----

static uint32_t *make(picture_t *picture, int width, int height, lv_color_format_t format)
{
    int stride = width * (format == LV_COLOR_FORMAT_RGB565 ? 2 : 4);
    free(picture->pixels);
    picture->pixels = malloc(stride * height);
    failed = failed || picture->pixels == NULL;
    picture->image = (lv_image_dsc_t){
        .header = {.magic = LV_IMAGE_HEADER_MAGIC, .cf = format, .w = width, .h = height, .stride = stride},
        .data_size = stride * height,
        .data = picture->pixels,
    };
    return picture->pixels;
}

// A quarter of the size, for the lives
static void shrink_ship(void)
{
    const uint32_t *from = ship.pixels;
    uint32_t *to = make(&life, LIFE_W, LIFE_H, LV_COLOR_FORMAT_ARGB8888);
    for (int i = 0; to && i < LIFE_W * LIFE_H; i++) {
        unsigned sum[4] = {0};
        for (int part = 0; part < 16; part++) {
            uint32_t c = from[(i / LIFE_W * 4 + part / 4) * ART_SHIP_W + i % LIFE_W * 4 + part % 4], opacity = c >> 24;
            sum[0] += (c & 255) * opacity;
            sum[1] += (c >> 8 & 255) * opacity;
            sum[2] += (c >> 16 & 255) * opacity;
            sum[3] += opacity;
        }
        unsigned all = LV_MAX(sum[3], 1);
        to[i] = sum[3] / 16 << 24 | sum[2] / all << 16 | sum[1] / all << 8 | sum[0] / all;
    }
}

enum { STEP_SKY, STEP_SMALL, STEP_ROCKS, STEP_END = STEP_ROCKS + SIZES * ART_TURNS };

void field_prepare(void)
{
    if (field_is_ready() || failed) {
        return;
    }
    if (step == STEP_SKY) {
        uint16_t *pixels = sky_line ? sky.pixels : (uint16_t *)make(&sky, GAME_SIZE, GAME_SIZE, LV_COLOR_FORMAT_RGB565);
        for (int i = 0; pixels && i < SKY_LINES; i++, sky_line++) {
            art_sky(pixels + sky_line * GAME_SIZE, sky_line);
        }
        step += sky_line >= GAME_SIZE;
        return;
    }
    if (step == STEP_SMALL) {
        make(&ship, ART_SHIP_W, ART_SHIP_H, LV_COLOR_FORMAT_ARGB8888);
        make(&shot, ART_SHOT_W, ART_SHOT_H, LV_COLOR_FORMAT_ARGB8888);
        for (int i = 0; i < ART_FLAMES; i++) {
            make(&flames[i], ART_FLAME_W, ART_FLAME_H, LV_COLOR_FORMAT_ARGB8888);
        }
        if (failed) {
            return;
        }
        art_ship(ship.pixels);
        art_shot(shot.pixels);
        for (int i = 0; i < ART_FLAMES; i++) {
            art_flame(flames[i].pixels, i);
        }
        shrink_ship();
    } else {
        int size = (step - STEP_ROCKS) / ART_TURNS, turn = (step - STEP_ROCKS) % ART_TURNS;
        int side = art_rock_side(game_rock_radius(size));
        uint32_t *pixels = make(&rocks[size][turn], side, side, LV_COLOR_FORMAT_ARGB8888);
        if (pixels) {
            art_rock(pixels, game_rock_radius(size), size, turn / (float)ART_TURNS);
        }
    }
    step++;
}

bool field_is_ready(void) { return step == STEP_END && !failed; }

int field_prepared(void)
{
    // The sky takes about as long as a third of the asteroids
    int done = sky_line * 25 / GAME_SIZE + LV_MAX(step - STEP_ROCKS, 0) * 75 / (STEP_END - STEP_ROCKS);
    return LV_MIN(done, 100);
}

static void drop(picture_t *picture)
{
    free(picture->pixels);
    picture->pixels = NULL;
}

void field_free(void)
{
    drop(&sky);
    drop(&ship);
    drop(&life);
    drop(&shot);
    for (int i = 0; i < ART_FLAMES; i++) {
        drop(&flames[i]);
    }
    for (int i = 0; i < SIZES * ART_TURNS; i++) {
        drop(&rocks[i / ART_TURNS][i % ART_TURNS]);
    }
}

// ---- Drawing ----

static lv_area_t around(float x, float y, float width, float height)
{
    int left = (int)floorf(x - width / 2), top = (int)floorf(y - height / 2);
    return (lv_area_t){left, top, left + (int)width - 1, top + (int)height - 1};
}

static void draw_picture(lv_layer_t *layer, const picture_t *picture, float x, float y, lv_opa_t opacity)
{
    lv_draw_image_dsc_t dsc;
    lv_draw_image_dsc_init(&dsc);
    dsc.src = &picture->image;
    dsc.opa = opacity;
    lv_area_t area = around(x, y, picture->image.header.w, picture->image.header.h);
    lv_draw_image(layer, &dsc, &area);
}

static void draw_disc(lv_layer_t *layer, float x, float y, float radius, lv_color_t color, lv_opa_t opacity)
{
    lv_draw_rect_dsc_t dsc;
    lv_draw_rect_dsc_init(&dsc);
    dsc.radius = LV_RADIUS_CIRCLE;
    dsc.bg_color = color;
    dsc.bg_opa = opacity;
    lv_area_t area = around(x, y, 2 * radius, 2 * radius);
    lv_draw_rect(layer, &dsc, &area);
}

static void draw_ring(lv_layer_t *layer, float x, float y, float radius, int width, lv_color_t color, lv_opa_t opacity)
{
    lv_draw_rect_dsc_t dsc;
    lv_draw_rect_dsc_init(&dsc);
    dsc.radius = LV_RADIUS_CIRCLE;
    dsc.bg_opa = LV_OPA_TRANSP;
    dsc.border_color = color;
    dsc.border_width = width;
    dsc.border_opa = opacity;
    lv_area_t area = around(x, y, 2 * radius, 2 * radius);
    lv_draw_rect(layer, &dsc, &area);
}

static float blast_radius(const blast_t *blast) { return blast->size < SIZES ? game_rock_radius(blast->size) : 70; }

static void draw_blast(lv_layer_t *layer, const blast_t *blast)
{
    float length = blast->size < SIZES ? 0.6f : 1.2f, r = blast_radius(blast);
    float t = LV_MIN(blast->age / length, 1), rest = 1 - t;
    float out = 1 - rest * rest; // quick first, then slower
    if (t < 0.35f) {
        draw_disc(layer, blast->x, blast->y, r * (0.5f + 1.2f * t), lv_color_hex(0xFFF3C4), 255 * (1 - t / 0.35f));
    }
    draw_ring(layer, blast->x, blast->y, r * (0.4f + 1.4f * out), 3, lv_color_hex(0xFFB45A), 150 * rest);
    for (int i = 0; i < SPARKS; i++) {
        float angle = i * 6.2832f / SPARKS + blast->x, far = r * (0.55f + 0.16f * (i * 5 % 9)) * out;
        float size = (i % 3 + 2.5f) * (0.35f + rest) * (r / 32);
        draw_disc(layer, blast->x + cosf(angle) * far, blast->y + sinf(angle) * far, LV_MAX(size, 1.5f),
                  lv_color_hex(i % 3 == 0 ? 0xFFE08A : i % 3 == 1 ? 0xFF8A3C : 0xB0785A), 255 * LV_MIN(1, 2 * rest));
    }
}

// Lives on the left, shots in the middle and bombs on the right, clear of the round corners
static void draw_hud(lv_layer_t *layer)
{
    for (int i = 0; i < GAME_LIVES; i++) {
        draw_picture(layer, &life, 62 + 27 * i, 40, i < game->lives ? LV_OPA_COVER : LV_OPA_20);
    }
    for (int i = 0; i < GAME_BOMBS; i++) {
        bool there = i < game->bombs;
        draw_disc(layer, 418 - 25 * i, 40, 8, there ? UI_ORANGE : UI_SURFACE_3, there ? LV_OPA_COVER : LV_OPA_50);
    }
    lv_draw_rect_dsc_t dsc;
    lv_draw_rect_dsc_init(&dsc);
    dsc.radius = 2;
    for (int i = 0; i < GAME_AMMO; i++) {
        bool there = i < game->ammo;
        dsc.bg_color = there ? lv_color_hex(0x5CD8FF) : UI_SURFACE_3;
        dsc.bg_opa = there ? LV_OPA_COVER : LV_OPA_50;
        lv_area_t area = around(240 + 12 * (i - (GAME_AMMO - 1) / 2.0f), 64, 6, 14);
        lv_draw_rect(layer, &dsc, &area);
    }
}

static void on_draw(lv_event_t *event)
{
    lv_layer_t *layer = lv_event_get_layer(event);
    draw_picture(layer, &sky, GAME_SIZE / 2, GAME_SIZE / 2, LV_OPA_COVER);
    lv_draw_rect_dsc_t line;
    lv_draw_rect_dsc_init(&line);
    line.bg_color = lv_color_hex(0x9FB4E8);
    for (int i = 0; i < STARS; i++) {
        line.bg_opa = 70 + 20 * i;
        lv_area_t area = around(stars[i].x, stars[i].y, 2, stars[i].speed / 14);
        lv_draw_rect(layer, &line, &area);
    }
    for (int i = 0; i < GAME_SHOTS; i++) {
        if (game->shots[i].on) {
            draw_picture(layer, &shot, game->shots[i].x, game->shots[i].y, LV_OPA_COVER);
        }
    }
    for (int i = 0; i < GAME_ROCKS; i++) {
        const rock_t *rock = &game->rocks[i];
        if (rock->on) {
            int turn = (int)floorf(rock->angle * ART_TURNS) % ART_TURNS;
            draw_picture(layer, &rocks[rock->size][turn < 0 ? turn + ART_TURNS : turn], rock->x, rock->y, LV_OPA_COVER);
        }
    }
    bool blinks = game->safe > 0 && (int)(game->safe * 8) % 2;
    if (!game->over) {
        draw_picture(layer, &flames[flame], game->x, GAME_SHIP_Y + 36 + ART_FLAME_H / 2, blinks ? LV_OPA_20 : LV_OPA_COVER);
        draw_picture(layer, &ship, game->x, GAME_SHIP_Y, blinks ? LV_OPA_40 : LV_OPA_COVER);
    }
    for (int i = 0; i < GAME_BLASTS; i++) {
        if (game->blasts[i].on) {
            draw_blast(layer, &game->blasts[i]);
        }
    }
    if (game->bombing >= 0) {
        float t = game->bombing / 0.5f;
        draw_ring(layer, game->x, GAME_SHIP_Y, 40 + 480 * t, 16, lv_color_hex(0xFFC46B), 220 * (1 - t));
    }
    draw_hud(layer);
}

// ---- What has changed ----

// Draw both where it was and where it is. An area without a size is nowhere.
static void move(int index, bool there, lv_area_t area)
{
    lv_area_t *old = &before[index];
    lv_area_t now = there ? area : (lv_area_t){0, 0, -1, -1};
    bool was_there = old->x2 >= old->x1;
    if (there && was_there) {
        lv_area_t both = {LV_MIN(old->x1, now.x1), LV_MIN(old->y1, now.y1), LV_MAX(old->x2, now.x2), LV_MAX(old->y2, now.y2)};
        lv_obj_invalidate_area(field, &both);
    } else if (there || was_there) {
        lv_obj_invalidate_area(field, there ? &now : old);
    }
    *old = now;
}

static void place_star(star_t *star, float y)
{
    *star = (star_t){rand() % GAME_SIZE, y, 120 + rand() % 180};
}

void field_update(const game_t *g, float dt)
{
    int index = 0;
    flame_for += dt;
    if (flame_for > 0.06f) {
        flame_for = 0;
        flame = (flame + 1) % ART_FLAMES;
    }
    // From the wings to the end of the flame
    move(index++, !g->over, (lv_area_t){g->x - ART_SHIP_W / 2 - 1, GAME_SHIP_Y - ART_SHIP_H / 2 - 1, g->x + ART_SHIP_W / 2 + 1,
                                        GAME_SHIP_Y + 36 + ART_FLAME_H + 1});
    for (int i = 0; i < GAME_ROCKS; i++) {
        int side = art_rock_side(game_rock_radius(g->rocks[i].size));
        move(index++, g->rocks[i].on, around(g->rocks[i].x, g->rocks[i].y, side, side));
    }
    for (int i = 0; i < GAME_SHOTS; i++) {
        move(index++, g->shots[i].on, around(g->shots[i].x, g->shots[i].y, ART_SHOT_W, ART_SHOT_H));
    }
    for (int i = 0; i < GAME_BLASTS; i++) {
        float size = 2 * 2.0f * blast_radius(&g->blasts[i]);
        move(index++, g->blasts[i].on, around(g->blasts[i].x, g->blasts[i].y, size, size));
    }
    for (int i = 0; i < STARS; i++) {
        stars[i].y += stars[i].speed * dt;
        if (stars[i].y > GAME_SIZE + 20) {
            place_star(&stars[i], -20);
        }
        move(index++, true, around(stars[i].x, stars[i].y, 4, stars[i].speed / 14 + 2));
    }
    move(index++, g->bombing >= 0, (lv_area_t){0, 0, GAME_SIZE - 1, GAME_SIZE - 1});
    int now = g->lives * 1000 + g->ammo * 10 + g->bombs;
    if (now != hud) {
        hud = now;
        lv_obj_invalidate_area(field, &(lv_area_t){40, 24, 440, 74});
    }
}

lv_obj_t *field_create(lv_obj_t *parent, const game_t *shown)
{
    game = shown;
    field = ui_box(parent);
    lv_obj_set_size(field, GAME_SIZE, GAME_SIZE);
    lv_obj_set_clickable(field, true);
    lv_obj_add_event_cb(field, on_draw, LV_EVENT_DRAW_MAIN, NULL);
    for (int i = 0; i < AREAS; i++) {
        before[i] = (lv_area_t){0, 0, -1, -1};
    }
    for (int i = 0; i < STARS; i++) {
        place_star(&stars[i], rand() % GAME_SIZE);
    }
    return field;
}
