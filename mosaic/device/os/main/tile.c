// App icons, cut to the rounded shape that Apple uses: a superellipse instead of circular corners.
#include <math.h>
#include <stdlib.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "pages.h"

typedef struct {
    lv_image_dsc_t image;
    uint16_t pixels[]; // followed by one byte of opacity per pixel
} picture_t;

static void on_deleted(lv_event_t *event)
{
    picture_t *picture = lv_event_get_user_data(event);
    lv_image_cache_drop(&picture->image);
    free(picture);
}

// Average of all pixels under each new pixel. LVGL's own scaling would skip some and look jagged.
static void shrink(const uint16_t *icon, uint16_t *pixels, int size)
{
    for (int i = 0; i < size * size; i++) {
        // Measured in 1/size of an old pixel, so that all borders are whole numbers
        int left = i % size * ICON_SIZE, right = left + ICON_SIZE;
        int top = i / size * ICON_SIZE, bottom = top + ICON_SIZE;
        uint32_t red = 0, green = 0, blue = 0;
        for (int y = top / size; y * size < bottom; y++) {
            int height = LV_MIN(bottom, (y + 1) * size) - LV_MAX(top, y * size);
            for (int x = left / size; x * size < right; x++) {
                uint32_t area = height * (LV_MIN(right, (x + 1) * size) - LV_MAX(left, x * size));
                uint16_t pixel = icon[y * ICON_SIZE + x];
                red += area * (pixel >> 11);
                green += area * (pixel >> 5 & 63);
                blue += area * (pixel & 31);
            }
        }
        const uint32_t all = ICON_SIZE * ICON_SIZE, half = all / 2;
        pixels[i] = (red + half) / all << 11 | (green + half) / all << 5 | (blue + half) / all;
    }
}

// Inside is where x^5 + y^5 < 1, with the centre at 0 and the edges at 1.
static void cut_corners(uint8_t *opacity, int size)
{
    float radius = size / 2.0f;
    for (int i = 0; i < size * size; i++) {
        float x = fabsf(i % size + 0.5f - radius) / radius, y = fabsf(i / size + 0.5f - radius) / radius;
        float x4 = x * x * x * x, y4 = y * y * y * y;
        float value = x4 * x + y4 * y;
        float distance = (1 - value) / (5 * sqrtf(x4 * x4 + y4 * y4) + 0.001f) * radius; // to the border, in pixels
        opacity[i] = LV_CLAMP(0.0f, distance + 0.5f, 1.0f) * 255;
    }
}

lv_obj_t *tile_create(lv_obj_t *parent, int size, const uint16_t *icon)
{
    lv_obj_t *tile = ui_box(parent);
    lv_obj_set_size(tile, size, size);
    const size_t count = size * size;
    picture_t *picture = heap_caps_malloc(sizeof(*picture) + count * 3, MALLOC_CAP_SPIRAM);
    if (picture == NULL) {
        return tile;
    }
    if (size == ICON_SIZE) {
        memcpy(picture->pixels, icon, count * 2);
    } else {
        shrink(icon, picture->pixels, size);
    }
    cut_corners((uint8_t *)(picture->pixels + count), size);
    picture->image = (lv_image_dsc_t){
        .header = {.magic = LV_IMAGE_HEADER_MAGIC, .cf = LV_COLOR_FORMAT_RGB565A8, .w = size, .h = size,
                   .stride = size * 2},
        .data_size = count * 3,
        .data = (const uint8_t *)picture->pixels,
    };
    lv_obj_t *image = lv_image_create(tile);
    lv_image_set_src(image, &picture->image);
    lv_obj_add_event_cb(image, on_deleted, LV_EVENT_DELETE, picture);
    return tile;
}
