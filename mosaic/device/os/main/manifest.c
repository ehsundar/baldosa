#include "manifest.h"

#include <stdlib.h>
#include <string.h>
#include "box.h"
#include "cJSON.h"
#include "mbedtls/base64.h"

static bool get_text(const cJSON *json, const char *key, char *text, size_t size)
{
    const char *value = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, key));
    return value && value[0] && strlcpy(text, value, size) < size;
}

static int get_int(const cJSON *json, const char *key)
{
    const cJSON *item = cJSON_GetObjectItemCaseSensitive(json, key);
    return cJSON_IsNumber(item) ? item->valueint : 0;
}

static bool id_is_valid(const char *id)
{
    return id[0] >= 'a' && id[0] <= 'z' && strspn(id, "abcdefghijklmnopqrstuvwxyz0123456789_") == strlen(id);
}

// Until December 2026, icons were 64 x 64 opacities of a white picture on one colour.
#define OLD_SIZE 64

static uint16_t mix(uint32_t color, int white)
{
    int red = color >> 16 & 255, green = color >> 8 & 255, blue = color & 255;
    red += (255 - red) * white / 255;
    green += (255 - green) * white / 255;
    blue += (255 - blue) * white / 255;
    return red >> 3 << 11 | green >> 2 << 5 | blue >> 3;
}

// The opacities are at the start of `icon`. They end before the first pixel of the centre, so they
// are still intact while that is drawn.
static void convert_old_icon(uint16_t *icon, uint32_t color)
{
    enum { EDGE = (ICON_SIZE - OLD_SIZE) / 2 };
    _Static_assert(OLD_SIZE * OLD_SIZE <= (EDGE * ICON_SIZE + EDGE) * sizeof(uint16_t), "would overwrite itself");
    const uint8_t *opacity = (const uint8_t *)icon;
    for (int i = 0; i < OLD_SIZE * OLD_SIZE; i++) {
        icon[(EDGE + i / OLD_SIZE) * ICON_SIZE + EDGE + i % OLD_SIZE] = mix(color, opacity[i]);
    }
    for (int i = 0; i < ICON_SIZE * ICON_SIZE; i++) {
        int x = i % ICON_SIZE - EDGE, y = i / ICON_SIZE - EDGE;
        if (x < 0 || x >= OLD_SIZE || y < 0 || y >= OLD_SIZE) {
            icon[i] = mix(color, 0);
        }
    }
}

static bool get_icon(const cJSON *json, uint16_t *icon)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, "icon"));
    const size_t size = ICON_SIZE * ICON_SIZE * sizeof(*icon);
    size_t length;
    if (!text || mbedtls_base64_decode((uint8_t *)icon, size, &length, (const uint8_t *)text, strlen(text)) != 0) {
        return false;
    }
    char color[8];
    if (length == OLD_SIZE * OLD_SIZE && get_text(json, "color", color, sizeof(color)) && color[0] == '#') {
        convert_old_icon(icon, strtoul(color + 1, NULL, 16));
        return true;
    }
    return length == size;
}

bool manifest_parse(const cJSON *json, manifest_t *manifest)
{
    memset(manifest, 0, sizeof(*manifest));
    if (!get_text(json, "id", manifest->id, sizeof(manifest->id)) || !id_is_valid(manifest->id)
        || !get_text(json, "name", manifest->name, sizeof(manifest->name))
        || !get_text(json, "summary", manifest->summary, sizeof(manifest->summary))) {
        return false;
    }
    manifest->version = get_int(json, "version");
    manifest->api = get_int(json, "api");
    manifest->size = get_int(json, "size");
    get_text(json, "sha256", manifest->sha256, sizeof(manifest->sha256));
    get_text(json, "file", manifest->file, sizeof(manifest->file));

    return manifest->version > 0 && manifest->api > 0 && get_icon(json, manifest->icon);
}

bool manifest_is_compatible(const manifest_t *manifest)
{
    return manifest->api >= BOX_API_OLDEST && manifest->api <= BOX_API;
}
