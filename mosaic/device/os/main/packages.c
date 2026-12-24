#include "packages.h"

#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include "apps.h"
#include "box_system.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "manifest.h"
#include "mbedtls/base64.h"
#include "runtime.h"
#include "src/libs/lodepng/lodepng.h"
#include "system.h"

#define FOLDER     "/files/packages"
#define TEMPORARY  FOLDER "/new" // without .json, so an interrupted installation is ignored
#define MAX        40
#define KEPT_ICONS 32 // of apps in the store

static const char *TAG = "packages";

// Made by board/pack.py from mosaic/apps, see CMakeLists.txt
#define FLASHED(name)                                                     \
    extern const char name##_start[] asm("_binary_" #name "_json_start"); \
    extern const char name##_end[] asm("_binary_" #name "_json_end");
FLASHED(home)
FLASHED(store)
FLASHED(settings)

static const struct {
    const char *id, *start, *end;
} flashed[] = {
    {"home", home_start, home_end},
    {"store", store_start, store_end},
    {"settings", settings_start, settings_end},
};
#define FLASHED_COUNT (sizeof(flashed) / sizeof(flashed[0]))

static package_t packages[MAX];
static int count;

static struct {
    char id[16];
    uint16_t *icon;
} kept[KEPT_ICONS];
static int next_kept;

// ---- Icons ----

// 8 bits per colour become 5 or 6. Spreads the rounding over neighbouring pixels, as board/icon.py does, or
// gradients would show stripes.
static uint16_t *decode_icon(const uint8_t *png, size_t size)
{
    static const uint8_t pattern[4][4] = {{0, 8, 2, 10}, {12, 4, 14, 6}, {3, 11, 1, 9}, {15, 7, 13, 5}};
    unsigned char *out = NULL;
    unsigned width = 0, height = 0;
    unsigned error = lodepng_decode32(&out, &width, &height, png, size);
    lv_draw_buf_t *picture = (lv_draw_buf_t *)out; // LVGL's version of the library returns one of these
    uint16_t *icon = NULL;
    if (error == 0 && picture && width == ICON_SIZE && height == ICON_SIZE) {
        icon = heap_caps_malloc(ICON_SIZE * ICON_SIZE * sizeof(*icon), MALLOC_CAP_SPIRAM);
    }
    for (int y = 0; icon && y < ICON_SIZE; y++) {
        const uint8_t *row = picture->data + y * picture->header.stride;
        for (int x = 0; x < ICON_SIZE; x++) {
            const uint8_t *pixel = row + 4 * x;
            int shift = pattern[y % 4][x % 4] * 16 + 8; // of 256
            int red = (pixel[0] * pixel[3] / 255 * 31 * 256 / 255 + shift) >> 8;
            int green = (pixel[1] * pixel[3] / 255 * 63 * 256 / 255 + shift) >> 8;
            int blue = (pixel[2] * pixel[3] / 255 * 31 * 256 / 255 + shift) >> 8;
            icon[y * ICON_SIZE + x] = red << 11 | green << 5 | blue;
        }
    }
    if (picture) {
        lv_draw_buf_destroy(picture);
    }
    if (icon == NULL) {
        ESP_LOGW(TAG, "an icon cannot be read (%u)", error);
    }
    return icon;
}

static uint16_t *decode_text_icon(const char *text)
{
    size_t length = text ? strlen(text) : 0, size = 0;
    uint8_t *png = length ? heap_caps_malloc(length, MALLOC_CAP_SPIRAM) : NULL;
    uint16_t *icon = NULL;
    if (png && mbedtls_base64_decode(png, length, &size, (const uint8_t *)text, length) == 0) {
        icon = decode_icon(png, size);
    }
    free(png);
    return icon;
}

void packages_keep_icon(const char *id, const uint8_t *png, size_t size)
{
    uint16_t *icon = decode_icon(png, size);
    if (icon == NULL) {
        return;
    }
    box_lock();
    free(kept[next_kept].icon); // whoever shows it has a copy
    strlcpy(kept[next_kept].id, id, sizeof(kept[0].id));
    kept[next_kept].icon = icon;
    next_kept = (next_kept + 1) % KEPT_ICONS;
    box_unlock();
}

const uint16_t *packages_icon(const char *id)
{
    const package_t *package = packages_find(id);
    if (package) {
        return package->icon;
    }
    const manifest_t *module = apps_find(id);
    if (module) { // before the store's, which may be of another version
        return module->icon;
    }
    for (int i = 0; i < KEPT_ICONS; i++) {
        if (kept[i].icon && strcmp(kept[i].id, id) == 0) {
            return kept[i].icon;
        }
    }
    return NULL;
}

// ---- Reading ----

static const char *text_of(const cJSON *json, const char *key)
{
    const char *text = cJSON_GetStringValue(cJSON_GetObjectItemCaseSensitive(json, key));
    return text ? text : "";
}

static bool is_flashed(const char *id)
{
    for (int i = 0; i < FLASHED_COUNT; i++) {
        if (strcmp(flashed[i].id, id) == 0) {
            return true;
        }
    }
    return false;
}

static void release(package_t *package)
{
    cJSON_Delete(package->json);
    free(package->icon);
    *package = (package_t){0};
}

// The server has checked the package. This is what the device itself depends on.
static const char *parse(const char *json, size_t size, package_t *package)
{
    *package = (package_t){.json = cJSON_ParseWithLength(json, size), .size = size};
    const char *id = text_of(package->json, "id"), *name = text_of(package->json, "name");
    const cJSON *version = cJSON_GetObjectItemCaseSensitive(package->json, "version");
    const cJSON *api = cJSON_GetObjectItemCaseSensitive(package->json, "api");
    const char *problem = NULL;
    if (!manifest_id_is_valid(id) || !name[0] || !cJSON_IsNumber(version) || version->valueint < 1
        || !cJSON_IsNumber(api) || !cJSON_IsObject(cJSON_GetObjectItemCaseSensitive(package->json, "screens"))) {
        problem = "This is not an app.";
    } else if (api->valueint > SYSTEM_API) {
        problem = "It needs a newer system.";
    }
    if (problem) {
        release(package);
        return problem;
    }
    strlcpy(package->id, id, sizeof(package->id));
    strlcpy(package->name, name, sizeof(package->name));
    package->version = version->valueint;
    package->system = is_flashed(id);
    package->icon = decode_text_icon(text_of(package->json, "icon"));
    cJSON_DeleteItemFromObjectCaseSensitive(package->json, "icon");
    return NULL;
}

static void get_path(char path[48], const char *id, const char *ending)
{
    snprintf(path, 48, FOLDER "/%s.%s", id, ending);
}

// In PSRAM with a zero at the end, or NULL
static char *read_file(const char *path, size_t *size)
{
    struct stat info;
    FILE *file = stat(path, &info) == 0 && info.st_size <= PACKAGE_JSON_MAX ? fopen(path, "rb") : NULL;
    if (file == NULL) {
        return NULL;
    }
    char *data = heap_caps_malloc(info.st_size + 1, MALLOC_CAP_SPIRAM);
    if (data && fread(data, 1, info.st_size, file) != info.st_size) {
        free(data);
        data = NULL;
    }
    fclose(file);
    if (data) {
        data[info.st_size] = '\0';
        *size = info.st_size;
    }
    return data;
}

static bool write_file(const char *path, const char *data, size_t size)
{
    FILE *file = fopen(path, "wb");
    bool written = file && fwrite(data, 1, size, file) == size;
    written = file && fclose(file) == 0 && written;
    if (!written) {
        unlink(path);
    }
    return written;
}

// ---- List ----

static int find(const char *id)
{
    for (int i = 0; i < count; i++) {
        if (strcmp(packages[i].id, id) == 0) {
            return i;
        }
    }
    return -1;
}

static int rank(const package_t *package)
{
    int i = 0;
    while (i < FLASHED_COUNT && strcmp(flashed[i].id, package->id) != 0) {
        i++;
    }
    return i;
}

static int by_rank_and_name(const void *a, const void *b)
{
    int difference = rank(a) - rank(b);
    return difference ? difference : strcasecmp(((const package_t *)a)->name, ((const package_t *)b)->name);
}

// Takes `package` over
static bool put(package_t *package)
{
    int place = find(package->id);
    if (place < 0 && count == MAX) {
        release(package);
        return false;
    }
    if (place < 0) {
        place = count++;
    } else {
        release(&packages[place]);
    }
    packages[place] = *package;
    qsort(packages, count, sizeof(package_t), by_rank_and_name);
    return true;
}

static void load_flashed(const char *id)
{
    for (int i = 0; i < FLASHED_COUNT; i++) {
        package_t package;
        if (strcmp(flashed[i].id, id) == 0) {
            const char *problem = parse(flashed[i].start, flashed[i].end - flashed[i].start, &package);
            if (problem == NULL) {
                put(&package);
            } else {
                ESP_LOGE(TAG, "%s in the firmware: %s", id, problem);
            }
        }
    }
}

static void load_file(const char *id)
{
    char path[48];
    get_path(path, id, "json");
    size_t size = 0;
    char *json = read_file(path, &size);
    package_t package = {0};
    const char *problem = json ? parse(json, size, &package) : "cannot be read";
    free(json);
    int place = find(id); // the one in the firmware
    if (problem || (place >= 0 && package.version <= packages[place].version)) {
        ESP_LOGW(TAG, "%s is not used: %s", path, problem ? problem : "the firmware has a newer one");
        release(&package);
        unlink(path);
        return;
    }
    package.downloaded = true;
    put(&package);
}

void packages_init(void)
{
    mkdir(FOLDER, 0777);
    mkdir(SYSTEM_DATA_FOLDER, 0777);
    for (int i = 0; i < FLASHED_COUNT; i++) {
        load_flashed(flashed[i].id);
    }
    // First the names: files are deleted along the way
    char ids[MAX][16];
    int found = 0;
    DIR *folder = opendir(FOLDER);
    for (struct dirent *entry; folder && (entry = readdir(folder));) {
        size_t length = strlen(entry->d_name);
        if (length > 5 && length <= 20 && strcmp(entry->d_name + length - 5, ".json") == 0 && found < MAX) {
            strlcpy(ids[found++], entry->d_name, length - 4);
        }
    }
    if (folder) {
        closedir(folder);
    }
    for (int i = 0; i < found; i++) {
        load_file(ids[i]);
    }
    for (int i = 0; i < count; i++) {
        ESP_LOGI(TAG, "%s %d%s", packages[i].id, packages[i].version, packages[i].downloaded ? ", downloaded" : "");
    }
}

int packages_count(void) { return count; }
const package_t *packages_get(int index) { return &packages[index]; }

const package_t *packages_find(const char *id)
{
    int place = find(id);
    return place < 0 ? NULL : &packages[place];
}

// ---- Changes ----

// The tag also tells which system refused or accepted the version: a newer one may think differently.
#define TAG_SYSTEM (SYSTEM_API * 1000 + BOX_API)

void packages_get_tag(const char *id, char etag[PACKAGE_TAG_SIZE])
{
    char path[48];
    size_t size = 0;
    get_path(path, id, "tag");
    char *text = read_file(path, &size);
    char *tag = text ? strchr(text, ' ') : NULL;
    strlcpy(etag, tag && atoi(text) == TAG_SYSTEM ? tag + 1 : "", PACKAGE_TAG_SIZE);
    free(text);
}

bool packages_is_from_store(const char *id)
{
    char path[48];
    struct stat info;
    get_path(path, id, "tag");
    return stat(path, &info) == 0;
}

void packages_save_tag(const char *id, const char *etag)
{
    char path[48], text[PACKAGE_TAG_SIZE + 12];
    get_path(path, id, "tag");
    if (etag && etag[0]) {
        write_file(path, text, snprintf(text, sizeof(text), "%d %s", TAG_SYSTEM, etag));
    } else {
        unlink(path);
    }
}

const char *packages_install(const char *id, const char *json, size_t size, const char *etag, bool *changed)
{
    package_t package;
    *changed = false;
    const char *problem = size <= PACKAGE_JSON_MAX ? parse(json, size, &package) : "It is too large.";
    if (problem == NULL && id && strcmp(package.id, id) != 0) {
        release(&package);
        problem = "This is another app.";
    }
    if (problem) {
        if (id && packages_find(id)) {
            packages_save_tag(id, etag); // do not download it again at every start
        }
        return problem;
    }

    box_lock();
    char name[16], path[48];
    strlcpy(name, package.id, sizeof(name));
    const package_t *present = packages_find(name);
    // The firmware's own stays unless there is something newer. A file can be replaced by the same version,
    // which happens while developing, and by an older one if the store went back to it.
    bool back = etag && !package.system;
    if (present && ((package.version < present->version && !back)
                    || (package.version == present->version && !present->downloaded))) {
        release(&package);
        packages_save_tag(name, etag);
        box_unlock();
        return NULL;
    }
    get_path(path, name, "json");
    // In one step, so the old version stays if power fails
    if (!write_file(TEMPORARY, json, size) || rename(TEMPORARY, path) != 0) {
        release(&package);
        problem = "Not enough storage.";
    } else {
        packages_save_tag(name, etag);
        package.downloaded = true;
        ESP_LOGI(TAG, "%s %d installed", name, package.version);
        if (put(&package)) {
            *changed = true;
            if (apps_find(name)) { // it was a native module before
                apps_replaced(name);
            }
            runtime_app_changed(name);
        } else {
            unlink(path);
            packages_save_tag(name, NULL);
            problem = "There are too many apps.";
        }
    }
    box_unlock();
    return problem;
}

void packages_remove(const char *id)
{
    int place = find(id);
    if (place < 0 || packages[place].system) {
        return;
    }
    char path[48];
    get_path(path, id, "json");
    unlink(path);
    packages_save_tag(id, NULL);
    system_forget(id);
    system_stop_timer(id);
    release(&packages[place]);
    count--;
    memmove(&packages[place], &packages[place + 1], (count - place) * sizeof(package_t));
    runtime_app_changed(id);
}

bool packages_revert(const char *id)
{
    int place = find(id);
    if (place < 0 || !packages[place].system || !packages[place].downloaded) {
        return false;
    }
    // Its tag stays, so that the same version is not downloaded again
    char path[48];
    get_path(path, id, "json");
    unlink(path);
    load_flashed(id);
    ESP_LOGW(TAG, "%s crashed: back to version %d in the firmware", id, packages_find(id)->version);
    return true;
}
