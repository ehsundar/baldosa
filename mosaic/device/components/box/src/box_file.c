// Files of apps, in the device and on the SD card
#include "box_private.h"

#include <dirent.h>
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include "bsp/esp-bsp.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_vfs_fat.h"
#include "sdmmc_cmd.h"

#define DEVICE    "/files/home"
#define CARD      BSP_SD_MOUNT_POINT "/mosaic"
#define ON_CARD   "card"
#define NAME_MAX_ 63
#define PATH_SIZE 128
#define RETRY_MS  5000 // looking for a card that is not there takes a while

static const char *TAG = "file";
static char app[16];

// ---- The card ----

bool box_card_is_there(void)
{
    static bool mounted, tried;
    static uint32_t tried_at;
    if (mounted && sdmmc_get_status(bsp_sdcard) == ESP_OK) {
        return true;
    }
    if (mounted) { // taken out
        esp_vfs_fat_sdcard_unmount(BSP_SD_MOUNT_POINT, bsp_sdcard);
        mounted = false;
    } else if (tried && lv_tick_elaps(tried_at) < RETRY_MS) {
        return false;
    }
    mounted = bsp_sdcard_mount() == ESP_OK;
    tried = true;
    tried_at = lv_tick_get();
    return mounted;
}

// ---- Names ----

static bool is_valid(const char *name)
{
    size_t length = strlen(name);
    return length <= NAME_MAX_ && name[0] != '/' && strstr(name, "..") == NULL && strstr(name, "//") == NULL
           && strspn(name, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-./") == length;
}

// Where it really is. False if there is no such place.
static bool get_path(const char *name, char path[PATH_SIZE])
{
    if (!app[0] || !is_valid(name)) {
        ESP_LOGE(TAG, "not a name: '%.64s'", name);
        return false;
    }
    size_t prefix = strlen(ON_CARD);
    if (strncmp(name, ON_CARD, prefix) == 0 && (name[prefix] == '/' || name[prefix] == '\0')) {
        snprintf(path, PATH_SIZE, CARD "/%s%s", app, name + prefix);
        return box_card_is_there();
    }
    snprintf(path, PATH_SIZE, DEVICE "/%s%s%s", app, name[0] ? "/" : "", name);
    return true;
}

// Make the folders that a file is in
static void make_folders(char *path)
{
    for (char *slash = strchr(path + 1, '/'); slash; slash = strchr(slash + 1, '/')) {
        *slash = '\0';
        mkdir(path, 0777); // most of them are there already
        *slash = '/';
    }
}

void box_file_select(const char *id)
{
    strlcpy(app, id ? id : "", sizeof(app));
}

// ---- Files ----

FILE *box_file_open(const char *name, const char *mode)
{
    char path[PATH_SIZE];
    if (!get_path(name, path)) {
        return NULL;
    }
    if (mode[0] != 'r') {
        make_folders(path);
    }
    return fopen(path, mode);
}

void *box_file_load(const char *name, size_t *size)
{
    char path[PATH_SIZE];
    struct stat info;
    if (!get_path(name, path) || stat(path, &info) != 0 || !S_ISREG(info.st_mode)) {
        return NULL;
    }
    FILE *file = fopen(path, "rb");
    char *data = file ? heap_caps_malloc(info.st_size + 1, MALLOC_CAP_SPIRAM) : NULL;
    if (data && fread(data, 1, info.st_size, file) != info.st_size) {
        free(data);
        data = NULL;
    }
    if (file) {
        fclose(file);
    }
    if (data) {
        data[info.st_size] = '\0';
        if (size) {
            *size = info.st_size;
        }
    }
    return data;
}

bool box_file_save(const char *name, const void *data, size_t size)
{
    char path[PATH_SIZE], temporary[PATH_SIZE + 1];
    if (!name[0] || !get_path(name, path)) {
        return false;
    }
    make_folders(path);
    snprintf(temporary, sizeof(temporary), "%s~", path);
    FILE *file = fopen(temporary, "wb");
    bool saved = file && fwrite(data, 1, size, file) == size;
    saved = file && fclose(file) == 0 && saved;
    if (saved && rename(temporary, path) != 0) { // FAT does not replace a file by renaming another
        saved = errno == EEXIST && unlink(path) == 0 && rename(temporary, path) == 0;
    }
    if (!saved) {
        ESP_LOGE(TAG, "cannot save %s", path);
        unlink(temporary);
    }
    return saved;
}

bool box_file_delete(const char *name)
{
    char path[PATH_SIZE];
    return name[0] && get_path(name, path) && unlink(path) == 0;
}

int box_file_list(const char *folder, void (*on_file)(const char *name, size_t size, void *user_data), void *user_data)
{
    char path[PATH_SIZE], file[PATH_SIZE + 256];
    DIR *open = get_path(folder, path) ? opendir(path) : NULL;
    int count = 0;
    for (struct dirent *entry; open && (entry = readdir(open));) {
        struct stat info;
        snprintf(file, sizeof(file), "%s/%s", path, entry->d_name);
        if (file[strlen(file) - 1] != '~' && stat(file, &info) == 0 && S_ISREG(info.st_mode)) {
            on_file(entry->d_name, info.st_size, user_data);
            count++;
        }
    }
    if (open) {
        closedir(open);
    }
    return count;
}

// A folder with everything in it. `path` is used for longer ones, and as it was afterwards.
static void delete_folder(char *path, size_t size)
{
    DIR *open = opendir(path);
    size_t length = strlen(path);
    for (struct dirent *entry; open && (entry = readdir(open));) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0
            || snprintf(path + length, size - length, "/%s", entry->d_name) >= size - length) {
            path[length] = '\0';
            continue;
        }
        if (entry->d_type == DT_DIR) {
            delete_folder(path, size);
        } else {
            unlink(path);
        }
        path[length] = '\0';
    }
    if (open) {
        closedir(open);
    }
    rmdir(path);
}

void box_file_forget(const char *id)
{
    char path[PATH_SIZE];
    snprintf(path, sizeof(path), DEVICE "/%s", id);
    if (id[0]) {
        delete_folder(path, sizeof(path));
    }
}

void box_file_forget_app(void) { box_file_forget(app); }
