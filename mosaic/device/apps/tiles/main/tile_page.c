#include "tile_page.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "box.h"

#define SIDE   (WALL_SIZE - 2 * UI_MARGIN)
#define RADIUS 24

static lv_obj_t *page, *frame; // NULL while it is closed
static uint16_t *pixels;
static lv_image_dsc_t image;
static intptr_t opened; // counts, so that an answer for a page that was left is noticed

static void on_deleted(lv_event_t *event)
{
    if (lv_event_get_target(event) == page) {
        page = frame = NULL;
        opened++;
        free(pixels);
        pixels = NULL;
    }
}

static void add_text(const lv_font_t *font, lv_color_t color, const char *text)
{
    if (text[0]) {
        lv_obj_t *label = ui_text(page, font, color, text);
        lv_obj_set_width(label, lv_pct(100));
        lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_WRAP);
    }
}

static void on_picture(int status, uint16_t *received, void *user_data)
{
    if ((intptr_t)user_data != opened || received == NULL) {
        free(received); // the colour of the tile stays
        return;
    }
    pixels = received;
    wall_round(pixels, SIDE, RADIUS);
    image = (lv_image_dsc_t){
        .header = {.magic = LV_IMAGE_HEADER_MAGIC, .cf = LV_COLOR_FORMAT_RGB565, .w = SIDE, .h = SIDE, .stride = SIDE * 2},
        .data_size = SIDE * SIDE * 2,
        .data = (const uint8_t *)pixels,
    };
    lv_obj_set_style_bg_opa(frame, LV_OPA_TRANSP, 0);
    lv_image_set_src(lv_image_create(frame), &image);
}

static void on_about(int status, const box_values_t *about, void *user_data)
{
    if ((intptr_t)user_data != opened) {
        return;
    }
    if (status != 200 || !about) {
        add_text(&ui_font_body, UI_TEXT_2, status == 404 ? "This tile has just changed." : "The rest cannot be loaded without a network.");
        return;
    }
    char owner[96];
    const char *name = box_get_text(box_get_values(about, "owner"), "display_name");
    snprintf(owner, sizeof(owner), name[0] ? "By %s" : "%s", name);
    add_text(&ui_font_body, UI_TEXT, box_get_text(about, "description"));
    add_text(&ui_font_body, UI_TEXT_2, box_get_text(about, "link_url"));
    add_text(&ui_font_body, UI_TEXT_2, box_get_text(about, "contact"));
    add_text(&ui_font_body, UI_TEXT_2, owner);
}

static lv_color_t to_color(uint16_t c) { return lv_color_make((c >> 11) * 255 / 31, (c >> 5 & 63) * 255 / 63, (c & 31) * 255 / 31); }

void tile_page_open(tile_at_t at, const tile_t *tile)
{
    char text[128], id[37];
    snprintf(text, sizeof(text), "Tile %d, %d", at.x, at.y);
    page = ui_page_push(text);
    lv_obj_add_event_cb(page, on_deleted, LV_EVENT_DELETE, NULL);
    opened++;
    if (tile == NULL) {
        add_text(&ui_font_title, UI_TEXT, "Nothing here yet");
        snprintf(text, sizeof(text), "Rent this tile on the website, and your picture is on the wall. Look for %d, %d.", at.x, at.y);
        add_text(&ui_font_body, UI_TEXT_2, text);
        return;
    }
    frame = ui_box(page);
    lv_obj_set_size(frame, SIDE, SIDE);
    lv_obj_set_style_radius(frame, RADIUS, 0);
    lv_obj_set_style_bg_color(frame, to_color(tile->accent), 0);
    lv_obj_set_style_bg_opa(frame, LV_OPA_COVER, 0);
    add_text(&ui_font_title, UI_TEXT, tile->title);
    if (tile->has_image) {
        uuid_write(&tile->image, id);
        snprintf(text, sizeof(text), "tiles/i/%s/1024.webp", id);
        box_public_picture(text, SIDE, on_picture, (void *)opened);
    }
    uuid_write(&tile->listing, id);
    snprintf(text, sizeof(text), "tiles/l/%s/r%d.json", id, tile->rev);
    box_public_ask(text, on_about, (void *)opened);
}
