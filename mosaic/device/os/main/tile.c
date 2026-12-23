#include <stdlib.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "pages.h"

typedef struct {
    lv_image_dsc_t image;
    uint8_t pixels[ICON_SIZE * ICON_SIZE];
} picture_t;

static lv_obj_t *create_background(lv_obj_t *parent, int size, lv_color_t color)
{
    lv_obj_t *tile = ui_box(parent);
    lv_obj_set_size(tile, size, size);
    lv_obj_set_style_radius(tile, size * 27 / 100, 0);
    lv_obj_set_style_bg_color(tile, color, 0);
    lv_obj_set_style_bg_opa(tile, LV_OPA_COVER, 0);
    return tile;
}

static void on_deleted(lv_event_t *event)
{
    picture_t *picture = lv_event_get_user_data(event);
    lv_image_cache_drop(&picture->image);
    free(picture);
}

lv_obj_t *tile_create(lv_obj_t *parent, int size, lv_color_t color, const uint8_t *pixels)
{
    lv_obj_t *tile = create_background(parent, size, color);
    picture_t *picture = heap_caps_malloc(sizeof(*picture), MALLOC_CAP_SPIRAM);
    if (picture == NULL) {
        return tile;
    }
    memcpy(picture->pixels, pixels, sizeof(picture->pixels));
    picture->image = (lv_image_dsc_t){
        .header = {.magic = LV_IMAGE_HEADER_MAGIC, .cf = LV_COLOR_FORMAT_A8, .w = ICON_SIZE, .h = ICON_SIZE,
                   .stride = ICON_SIZE},
        .data_size = sizeof(picture->pixels),
        .data = picture->pixels,
    };
    lv_obj_t *image = lv_image_create(tile);
    lv_image_set_src(image, &picture->image);
    lv_obj_set_style_image_recolor(image, UI_TEXT, 0);
    lv_obj_set_style_image_recolor_opa(image, LV_OPA_COVER, 0);
    lv_obj_center(image);
    lv_obj_add_event_cb(image, on_deleted, LV_EVENT_DELETE, picture);
    return tile;
}

lv_obj_t *tile_create_symbol(lv_obj_t *parent, int size, lv_color_t color, const char *icon)
{
    lv_obj_t *tile = create_background(parent, size, color);
    lv_obj_center(ui_icon(tile, &ui_font_icons_48, UI_TEXT, icon));
    return tile;
}
