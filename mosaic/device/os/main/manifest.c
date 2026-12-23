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

bool manifest_parse(const cJSON *json, manifest_t *manifest)
{
    memset(manifest, 0, sizeof(*manifest));
    char color[8];
    if (!get_text(json, "id", manifest->id, sizeof(manifest->id)) || !id_is_valid(manifest->id)
        || !get_text(json, "name", manifest->name, sizeof(manifest->name))
        || !get_text(json, "summary", manifest->summary, sizeof(manifest->summary))
        || !get_text(json, "color", color, sizeof(color)) || color[0] != '#') {
        return false;
    }
    manifest->color = strtoul(color + 1, NULL, 16);
    manifest->version = get_int(json, "version");
    manifest->api = get_int(json, "api");
    manifest->size = get_int(json, "size");
    get_text(json, "sha256", manifest->sha256, sizeof(manifest->sha256));
    get_text(json, "file", manifest->file, sizeof(manifest->file));

    const char *icon = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, "icon"));
    size_t length;
    return manifest->version > 0 && manifest->api > 0 && icon
           && mbedtls_base64_decode(manifest->icon, sizeof(manifest->icon), &length, (const uint8_t *)icon,
                                    strlen(icon)) == 0
           && length == sizeof(manifest->icon);
}

bool manifest_is_compatible(const manifest_t *manifest)
{
    return manifest->api >= BOX_API_OLDEST && manifest->api <= BOX_API;
}
