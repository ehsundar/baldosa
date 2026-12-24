#include "splash.h"

#include <math.h>
#include <stdlib.h>
#include "box_system.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "wordmark.h"

// The design's own colours, not those of the UI kit
#define NIGHT  lv_color_hex(0x0B1310)
#define UNLIT  lv_color_hex(0x1F2A24)
#define GLOW   lv_color_hex(0x3A3A29)
#define GOLD   lv_color_hex(0xD4B26A)
#define BRIGHT lv_color_hex(0xE3C47E)
#define ROSE   lv_color_hex(0xC4877A)
#define SLATE  lv_color_hex(0x6F7A70)
#define CREAM  lv_color_hex(0xEFE4D1)

#define PITCH    96 // from one tile to the next
#define TILE     86
#define BIG_TILE 182
#define SQUARE   26
#define NAME_X   51
#define NAME_Y   238
#define NAME_END 350 // letters rise from behind the row that starts just below

#define FINISHED_MS 1000
#define LOOP_MS     1600 // what goes on after that if the start takes longer
#define TICK_MS     5    // as often as LVGL can draw

static const char *TAG = "splash";

// When things happen, in milliseconds
typedef struct {
    int start, length;
} span_t;

static const span_t row_2_slides = {90, 450}, row_3_slides = {60, 520}, edges_turn_gold = {260, 240};
static const span_t rose_pops = {380, 220}, slate_pops = {470, 220}, tile_grows = {530, 270};
static const span_t others_shrink = {530, 110}, nudge = {560, 260}, glow = {580, 190}, outline = {740, 200};
static const span_t outline_breathes = {FINISHED_MS, 700}, rose_hops = {FINISHED_MS + 800, 300},
                    slate_hops = {FINISHED_MS + 1100, 300};

// What moves when. Only these parts of the screen are drawn again and sent to the display.
static const struct {
    span_t when;
    lv_area_t area;
} changes[] = {
    {{0, 360}, {0, 0, 479, 116}},       // the upper rows and the lowest one pop up
    {{0, 360}, {0, 442, 479, 479}},     //
    {{0, 545}, {0, 117, 479, 213}},     // the rows that also slide
    {{0, 585}, {0, 350, 479, 447}},     //
    {{380, 225}, {80, 383, 111, 414}},  // rose
    {{470, 225}, {368, 383, 399, 414}}, // slate
    // The name, up to the very end: splash_finish() waits for a picture of that time
    {{470, FINISHED_MS - 470}, {NAME_X, 228, NAME_X + WORDMARK_WIDTH - 1, NAME_END - 1}},
    {{530, 315}, {140, 0, 479, 216}},   // the big tile and its neighbours
    {{740, 205}, {236, 17, 435, 216}},  // its outline
    {{FINISHED_MS, 705}, {234, 15, 437, 218}},
    {{FINISHED_MS + 800, 305}, {83, 378, 108, 411}},
    {{FINISHED_MS + 1100, 305}, {371, 378, 396, 411}},
};

static lv_obj_t *screen;
static lv_timer_t *timer;
static lv_draw_buf_t *name; // how much of each pixel the name covers. NULL if there was no memory
static uint32_t started;    // when the first picture was drawn
static int now;             // the time of the picture, the same for all strips that LVGL draws it in
static int drawn;           // the time of the last one, or -1
static int pictures;
static bool finishing;

// ---- Motion ----

// 0 before, 1 after
static float progress(span_t span)
{
    return LV_CLAMP(0.0f, (float)(now - span.start) / span.length, 1.0f);
}

// Moves from 0 to 1. The higher `spring`, the further it goes past the end before it settles: 1.7 is about 10 %
static float ease(span_t span, float spring)
{
    float u = progress(span) - 1;
    return 1 + (spring + 1) * u * u * u + spring * u * u;
}

static float out_and_back(span_t span)
{
    return sinf(progress(span) * (float)M_PI);
}

static lv_color_t blend(lv_color_t from, lv_color_t to, float part)
{
    return lv_color_mix(to, from, (uint8_t)(part * 255));
}

// ---- Drawing ----

static void fill(lv_layer_t *layer, float left, float top, float size, float radius, lv_color_t color)
{
    lv_area_t area = {lroundf(left), lroundf(top), lroundf(left + size) - 1, lroundf(top + size) - 1};
    const lv_area_t *clip = &layer->_clip_area;
    if (area.x2 < area.x1 || area.x2 < clip->x1 || area.x1 > clip->x2 || area.y2 < clip->y1 || area.y1 > clip->y2) {
        return;
    }
    lv_draw_rect_dsc_t rect;
    lv_draw_rect_dsc_init(&rect);
    rect.bg_color = color;
    rect.radius = lroundf(radius);
    lv_draw_rect(layer, &rect, &area);
}

// `scale` changes the size around the centre
static void fill_scaled(lv_layer_t *layer, float x, float y, int size, int radius, float scale, lv_color_t color)
{
    fill(layer, x - size * scale / 2, y - size * scale / 2, size * scale, radius * scale, color);
}

// One after the other, from the top left to the bottom right
static float pop_up(int row, int column)
{
    return ease((span_t){14 * row + 17 * column, 210}, 1.68f);
}

// Rows 0, 1 and 4, which stay in their places. The big tile pushes those around it away and lights them
static void draw_still_rows(lv_layer_t *layer)
{
    static const int16_t rows[][2] = {{0, -27}, {1, 69}, {4, 495}}; // number and centre
    float push = 8 * out_and_back(nudge);
    lv_color_t lit = blend(UNLIT, GLOW, progress(glow));
    for (int i = 0; i < 3; i++) {
        int row = rows[i][0];
        for (int column = 0; column < 6; column++) {
            float x = PITCH * column, y = rows[i][1], scale = pop_up(row, column);
            lv_color_t color = UNLIT;
            if (row == 0 && (column == 3 || column == 4)) {
                y -= push;
                color = lit;
            } else if (row == 1 && (column == 2 || column == 5)) {
                x += column == 2 ? -push : push;
                color = lit;
            } else if (row == 1 && column >= 3) {
                scale = now < others_shrink.start ? scale : 1 - progress(others_shrink);
            }
            fill_scaled(layer, x, y, TILE, 10, scale, color);
        }
    }
}

// Rows 2 and 3 pass each other. They have more tiles than fit, so that no end shows
static void draw_sliding_rows(lv_layer_t *layer)
{
    float push = 8 * out_and_back(nudge), light = progress(edges_turn_gold);
    float shift = -4 * PITCH * (1 - ease(row_2_slides, 0.68f));
    float pop = ease((span_t){30, 210}, 1.68f);
    for (int column = -1; column <= 10; column++) {
        float x = PITCH * column + shift, scale = pop;
        lv_color_t color = UNLIT;
        if (column == 3) {
            continue; // the big tile
        } else if (column == 0) {
            color = blend(UNLIT, GOLD, light);
        } else if (column == 2 || column == 5) {
            x += column == 2 ? -push : push;
            color = blend(UNLIT, GLOW, progress(glow));
        } else if (column == 4 && now >= others_shrink.start) {
            scale = 1 - progress(others_shrink);
        }
        fill_scaled(layer, x, 165, TILE, 10, scale, color);
    }

    shift = 3 * PITCH * (1 - ease(row_3_slides, 0.49f));
    pop = ease((span_t){50, 210}, 1.68f);
    for (int column = -4; column <= 6; column++) {
        fill_scaled(layer, PITCH * column + shift, 399, TILE, 10, pop, column == 5 ? blend(UNLIT, GOLD, light) : UNLIT);
    }
    if (now >= rose_pops.start) {
        fill_scaled(layer, PITCH + shift, 399 - 6 * out_and_back(rose_hops), SQUARE, 5, ease(rose_pops, 2.3f), ROSE);
    }
    if (now >= slate_pops.start) {
        fill_scaled(layer, 4 * PITCH + shift, 399 - 6 * out_and_back(slate_hops), SQUARE, 5, ease(slate_pops, 2.3f),
                    SLATE);
    }
}

// It comes with its row, stops, and grows with its lower left corner in place
static void draw_big_tile(lv_layer_t *layer)
{
    float left = 245 - 4 * PITCH * (1 - ease(row_2_slides, 0.68f)), bottom = 208;
    float growth = ease(tile_grows, 1.59f), size = TILE + (BIG_TILE - TILE) * growth, radius = 10 + 4 * growth;
    if (now >= outline.start) {
        float out = 7 * ease(outline, 1.71f) + 2 * out_and_back(outline_breathes), in = out - 3;
        fill(layer, left - out, bottom - size - out, size + 2 * out, radius + out, BRIGHT);
        if (in > 0) {
            fill(layer, left - in, bottom - size - in, size + 2 * in, radius + in, NIGHT);
        }
    }
    fill(layer, left, bottom - size, size, radius, BRIGHT);
}

static void draw_name(lv_layer_t *layer)
{
    const lv_area_t clip = layer->_clip_area;
    for (int i = 0; name && i < WORDMARK_LETTERS; i++) {
        span_t rise = {470 + 35 * i, 280};
        if (now < rise.start) {
            break;
        }
        int top = NAME_Y + lroundf(116 * (1 - ease(rise, 1.10f))), left, right;
        wordmark_letter(i, &left, &right);
        // The whole name, of which only this letter gets through
        lv_area_t letter = {NAME_X + left, top, NAME_X + right - 1, LV_MIN(top + WORDMARK_HEIGHT, NAME_END) - 1};
        letter = (lv_area_t){LV_MAX(letter.x1, clip.x1), LV_MAX(letter.y1, clip.y1), LV_MIN(letter.x2, clip.x2),
                             LV_MIN(letter.y2, clip.y2)};
        if (letter.x1 > letter.x2 || letter.y1 > letter.y2) {
            continue;
        }
        layer->_clip_area = letter;
        lv_draw_image_dsc_t image;
        lv_draw_image_dsc_init(&image);
        image.src = name;
        image.recolor = CREAM; // the colour of a picture that is only a mask
        lv_area_t area = {NAME_X, top, NAME_X + WORDMARK_WIDTH - 1, top + WORDMARK_HEIGHT - 1};
        lv_draw_image(layer, &image, &area);
    }
    layer->_clip_area = clip;
}

static void on_draw(lv_event_t *event)
{
    lv_layer_t *layer = lv_event_get_layer(event);
    if (drawn < 0) {
        started = lv_tick_get();
    }
    if (now != drawn) {
        pictures++;
    }
    draw_still_rows(layer);
    draw_sliding_rows(layer);
    draw_big_tile(layer);
    draw_name(layer);
    drawn = now;
}

// ---- Time ----

// The clock decides where everything is. A slow picture makes the animation less smooth, but never longer
static void on_tick(lv_timer_t *unused)
{
    if (drawn < 0) {
        return;
    }
    int before = now, elapsed = lv_tick_elaps(started);
    now = elapsed < FINISHED_MS ? elapsed
          : finishing           ? FINISHED_MS
                                : FINISHED_MS + (elapsed - FINISHED_MS) % LOOP_MS;
    // Also what has just ended, so that it is seen in its last position. When the loop starts again, `before` is
    // the later time
    int from = LV_MIN(before, now), to = LV_MAX(before, now);
    for (int i = 0; i < sizeof(changes) / sizeof(changes[0]); i++) {
        if (from != to && changes[i].when.start <= to && changes[i].when.start + changes[i].when.length >= from) {
            lv_obj_invalidate_area(screen, &changes[i].area);
        }
    }
}

static void on_unloaded(lv_event_t *event)
{
    lv_obj_delete_async(screen);
}

static void on_deleted(lv_event_t *event)
{
    lv_timer_delete(timer);
    if (name) {
        lv_draw_buf_destroy(name);
    }
    screen = NULL;
    timer = NULL;
    name = NULL;
}

// ---- Start and end ----

static void wait_until_drawn(int time)
{
    for (bool done = false; !done;) {
        box_lock();
        done = drawn >= time;
        box_unlock();
        if (!done) {
            vTaskDelay(pdMS_TO_TICKS(TICK_MS));
        }
    }
}

void splash_start(void)
{
    box_lock();
    now = 0;
    drawn = -1;
    pictures = 0;
    finishing = false;
    screen = ui_screen();
    lv_obj_set_style_bg_color(screen, NIGHT, 0);
    lv_obj_add_event_cb(screen, on_draw, LV_EVENT_DRAW_MAIN, NULL);
    lv_obj_add_event_cb(screen, on_unloaded, LV_EVENT_SCREEN_UNLOADED, NULL);
    lv_obj_add_event_cb(screen, on_deleted, LV_EVENT_DELETE, NULL);
    name = lv_draw_buf_create(WORDMARK_WIDTH, WORDMARK_HEIGHT, LV_COLOR_FORMAT_A8, LV_STRIDE_AUTO);
    if (name && !wordmark_draw(name->data, name->header.stride)) {
        lv_draw_buf_destroy(name);
        name = NULL;
    }
    timer = lv_timer_create(on_tick, TICK_MS, NULL);
    lv_screen_load(screen);
    box_unlock();
    wait_until_drawn(0);
}

void splash_finish(void)
{
    box_lock();
    finishing = true;
    if (now > FINISHED_MS) {
        drawn = 0; // in the loop: wait for the finished wall
    }
    box_unlock();
    wait_until_drawn(FINISHED_MS);
    ESP_LOGI(TAG, "%d pictures in %u ms", pictures, (unsigned)lv_tick_elaps(started));
}
