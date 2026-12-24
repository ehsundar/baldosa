#include "splash.h"

#include <stdlib.h>
#include "box_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "wordmark.h"

// The design's own colours, not those of the UI kit
#define NIGHT   lv_color_hex(0x0B1310)
#define UNLIT   lv_color_hex(0x1F2A24)
#define GLOW_1  lv_color_hex(0x3A3A29)
#define GLOW_2  lv_color_hex(0x8A7A4E)
#define GOLD    lv_color_hex(0xD4B26A)
#define BRIGHT  lv_color_hex(0xE3C47E)
#define ROSE    lv_color_hex(0xC4877A)
#define SLATE   lv_color_hex(0x6F7A70)
#define CREAM   lv_color_hex(0xEFE4D1)

#define ROWS    5
#define COLUMNS 6
#define TILE    86
#define NAME_X  51
#define NAME_Y  238

#define FINISHED    11   // the frame with everything lit
#define IDLE        12   // the same without the outline, now and then if the start takes long
#define FINISHED_MS 1600
#define IDLE_MS     500
#define SHOW_MS     400  // so that the name can be read before the launcher replaces it
#define TICK_MS     10

typedef struct {
    int16_t x, y, width, height;
} box_area_t;

// When each frame starts, and what it changes. Only that is drawn and sent to the display.
static const struct {
    int start_ms;
    box_area_t changed[2];
} frames[] = {
    [1] = {400, {{0, 122, 43, 86}}},
    [2] = {480, {{0, 122, 43, 86}, {437, 356, 43, 86}}},
    [3] = {560, {{437, 356, 43, 86}, {83, 386, 26, 26}}},
    [4] = {680, {{371, 386, 26, 26}}},
    [5] = {980, {{245, 26, 182, 182}}},
    [6] = {1140, {{245, 26, 182, 182}}},
    [7] = {1220, {{245, 26, 182, 182}}},
    [8] = {1300, {{149, 0, 331, 208}}},
    [9] = {1420, {{238, 19, 196, 196}}},
    [10] = {1620, {{NAME_X, NAME_Y, WORDMARK_WIDTH, WORDMARK_HEIGHT}}},
    [FINISHED] = {1700, {{NAME_X, NAME_Y, WORDMARK_WIDTH, WORDMARK_HEIGHT}}},
};
static const box_area_t outline = {238, 19, 196, 196};

static lv_obj_t *screen;
static lv_timer_t *timer;
static lv_draw_buf_t *name; // how much of each pixel the name covers. NULL if there was no memory
static uint32_t started;    // when the first frame was drawn
static int frame, drawn;    // `drawn` is -1 before the first one
static bool finishing;

// ---- Drawing ----

static void fill(lv_layer_t *layer, int x, int y, int size, int radius, lv_color_t color)
{
    lv_draw_rect_dsc_t rect;
    lv_draw_rect_dsc_init(&rect);
    rect.bg_color = color;
    rect.radius = radius;
    lv_area_t area = {x, y, x + size - 1, y + size - 1};
    lv_draw_rect(layer, &rect, &area);
}

static lv_color_t tile_color(int row, int column)
{
    if (row == 2 && column == 0 && frame >= 1) {
        return frame == 1 ? GLOW_2 : GOLD;
    }
    if (row == 3 && column == 5 && frame >= 2) {
        return frame == 2 ? GLOW_2 : GOLD;
    }
    bool above = row == 0 && (column == 3 || column == 4);
    bool beside = (row == 1 || row == 2) && (column == 2 || column == 5);
    return frame >= 8 && (above || beside) ? GLOW_1 : UNLIT;
}

static void on_draw(lv_event_t *event)
{
    static const int16_t tops[ROWS] = {-70, 26, 122, 356, 452}; // the name goes between the third and the fourth
    lv_layer_t *layer = lv_event_get_layer(event);
    bool moved_in = frame >= 5; // one big tile instead of four

    for (int row = 0; row < ROWS; row++) {
        for (int column = 0; column < COLUMNS; column++) {
            bool replaced = (row == 1 || row == 2) && (column == 3 || column == 4);
            if (!moved_in || !replaced) {
                fill(layer, -43 + 96 * column, tops[row], TILE, 10, tile_color(row, column));
            }
        }
    }
    if (frame >= 3) {
        fill(layer, 83, 386, 26, 5, ROSE);
    }
    if (frame >= 4) {
        fill(layer, 371, 386, 26, 5, SLATE);
    }
    if (frame >= 9 && frame != IDLE) {
        fill(layer, outline.x, outline.y, outline.width, 21, BRIGHT);
        fill(layer, 241, 22, 190, 18, NIGHT);
    }
    if (moved_in) {
        fill(layer, 245, 26, 182, 14, frame == 5 ? UNLIT : frame == 6 ? GLOW_1 : frame == 7 ? GLOW_2 : BRIGHT);
    }
    if (frame >= 10 && name) {
        lv_draw_image_dsc_t image;
        lv_draw_image_dsc_init(&image);
        image.src = name;
        image.recolor = frame == 10 ? SLATE : CREAM; // the colour of a picture that is only a mask
        lv_area_t area = {NAME_X, NAME_Y, NAME_X + WORDMARK_WIDTH - 1, NAME_Y + WORDMARK_HEIGHT - 1};
        lv_draw_image(layer, &image, &area);
    }

    if (drawn < 0) {
        started = lv_tick_get();
    }
    drawn = frame;
}

// ---- Time ----

static void redraw(const box_area_t *box)
{
    if (box->width > 0) {
        lv_area_t area = {box->x, box->y, box->x + box->width - 1, box->y + box->height - 1};
        lv_obj_invalidate_area(screen, &area);
    }
}

// The clock decides on the frame. If the start kept LVGL waiting, everything missed is drawn at once.
static void on_tick(lv_timer_t *unused)
{
    if (drawn < 0) {
        return;
    }
    int elapsed = lv_tick_elaps(started);
    while (frame < FINISHED && elapsed >= frames[frame + 1].start_ms) {
        frame++;
        redraw(&frames[frame].changed[0]);
        redraw(&frames[frame].changed[1]);
    }
    if (frame >= FINISHED) {
        int beat = (elapsed - frames[FINISHED].start_ms) % (FINISHED_MS + IDLE_MS);
        int next = beat >= FINISHED_MS && !finishing ? IDLE : FINISHED;
        if (next != frame) {
            frame = next;
            redraw(&outline);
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

static bool is_done(void)
{
    box_lock();
    bool done = drawn == FINISHED && lv_tick_elaps(started) >= frames[FINISHED].start_ms + SHOW_MS;
    box_unlock();
    return done;
}

static bool is_visible(void)
{
    box_lock();
    bool visible = drawn >= 0;
    box_unlock();
    return visible;
}

void splash_start(void)
{
    box_lock();
    frame = 0;
    drawn = -1;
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
    while (!is_visible()) {
        vTaskDelay(pdMS_TO_TICKS(TICK_MS));
    }
}

void splash_finish(void)
{
    box_lock();
    finishing = true; // end with the outline
    box_unlock();
    while (!is_done()) {
        vTaskDelay(pdMS_TO_TICKS(TICK_MS));
    }
}
