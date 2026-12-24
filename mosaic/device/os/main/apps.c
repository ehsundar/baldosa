#include "apps.h"

#include <dirent.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include "box_system.h"
#include "cJSON.h"
#include "esp_heap_caps.h"
#include "esp_littlefs.h"
#include "esp_log.h"
#include "mbedtls/pk.h"
#include "packages.h"
#include "psa/crypto.h"
#include "runtime.h"
#include "system.h"

#define FOLDER    "/files/apps"
#define SIGNATURE 384 // bytes
#define UNSIGNED  "It is not signed with the key of this system."
#define TEMPORARY "/files/apps/new" // without .app, so an interrupted installation is ignored

static const char *TAG = "apps";
static manifest_t *apps;
static int count;

// ---- Packages: "MAPP", length of the JSON (32 bits), JSON, padding to 4 bytes, ELF file, signature ----

typedef struct {
    char magic[4];
    uint32_t json_size;
} header_t;

static bool header_is_valid(const header_t *header, size_t file_size)
{
    return memcmp(header->magic, "MAPP", 4) == 0 && header->json_size < 64 * 1024
           && sizeof(*header) + header->json_size < file_size;
}

// Code can do anything the board can, so it has to come from who made the system (ADR-0056): the last bytes are an
// RSA signature (PKCS #1 v1.5, SHA-256) of everything before them, made with the key that signs the system.
static bool is_signed(const uint8_t *package, size_t size)
{
    extern const uint8_t key_start[] asm("_binary_signing_key_pub_der_start"), key_end[] asm("_binary_signing_key_pub_der_end");
    if (size <= SIGNATURE) {
        return false;
    }
    uint8_t hash[32];
    size_t length;
    mbedtls_pk_context key;
    mbedtls_pk_init(&key);
    bool valid = psa_crypto_init() == PSA_SUCCESS
                 && psa_hash_compute(PSA_ALG_SHA_256, package, size - SIGNATURE, hash, sizeof(hash), &length) == PSA_SUCCESS
                 && mbedtls_pk_parse_public_key(&key, key_start, key_end - key_start) == 0
                 && mbedtls_pk_verify(&key, MBEDTLS_MD_SHA256, hash, length, package + size - SIGNATURE, SIGNATURE) == 0;
    mbedtls_pk_free(&key);
    return valid;
}

static size_t code_offset(const header_t *header)
{
    return (sizeof(*header) + header->json_size + 3) & ~3u;
}

static bool parse(const char *json, size_t size, manifest_t *manifest)
{
    cJSON *tree = cJSON_ParseWithLength(json, size);
    bool valid = manifest_parse(tree, manifest);
    cJSON_Delete(tree);
    return valid;
}

static void get_path(const char *id, char path[48])
{
    snprintf(path, 48, FOLDER "/%s.app", id);
}

static bool read_manifest(const char *path, manifest_t *manifest)
{
    struct stat info;
    FILE *file = stat(path, &info) == 0 ? fopen(path, "rb") : NULL;
    if (file == NULL) {
        return false;
    }
    header_t header;
    bool valid = fread(&header, sizeof(header), 1, file) == 1 && header_is_valid(&header, info.st_size);
    char *json = valid ? heap_caps_malloc(header.json_size, MALLOC_CAP_SPIRAM) : NULL;
    valid = json && fread(json, header.json_size, 1, file) == 1 && parse(json, header.json_size, manifest);
    manifest->size = info.st_size;
    free(json);
    fclose(file);
    return valid;
}

// ---- List of installed apps ----

static int by_name(const void *a, const void *b)
{
    return strcasecmp(((const manifest_t *)a)->name, ((const manifest_t *)b)->name);
}

static void scan(void)
{
    count = 0;
    DIR *folder = opendir(FOLDER);
    if (folder == NULL) {
        return;
    }
    for (struct dirent *entry; (entry = readdir(folder));) {
        size_t length = strlen(entry->d_name);
        if (length < 5 || length > 19 || strcmp(entry->d_name + length - 4, ".app") != 0) {
            continue;
        }
        manifest_t *grown = heap_caps_realloc(apps, (count + 1) * sizeof(*apps), MALLOC_CAP_SPIRAM);
        if (grown == NULL) {
            break;
        }
        apps = grown;
        char path[48];
        snprintf(path, sizeof(path), FOLDER "/%.19s", entry->d_name);
        if (read_manifest(path, &apps[count])) {
            apps[count].from_store = packages_is_from_store(apps[count].id);
            count++;
        } else {
            ESP_LOGE(TAG, "%s is damaged", path);
        }
    }
    closedir(folder);
    if (count) {
        qsort(apps, count, sizeof(*apps), by_name);
    }
}

static void *json_malloc(size_t size)
{
    return heap_caps_malloc(size, MALLOC_CAP_SPIRAM);
}

void apps_init(void)
{
    cJSON_InitHooks(&(cJSON_Hooks){.malloc_fn = json_malloc, .free_fn = free});
    esp_vfs_littlefs_conf_t config = {
        .base_path = "/files", .partition_label = "files", .format_if_mount_failed = true,
    };
    esp_err_t error = esp_vfs_littlefs_register(&config);
    if (error != ESP_OK) {
        ESP_LOGE(TAG, "no storage for apps: %s", esp_err_to_name(error));
        return;
    }
    mkdir(FOLDER, 0777);
    scan();
    ESP_LOGI(TAG, "%d installed, %d KB free", count, apps_free_kb());
}

int apps_count(void)
{
    return count;
}

const manifest_t *apps_get(int index)
{
    return &apps[index];
}

const manifest_t *apps_find(const char *id)
{
    for (int i = 0; i < count; i++) {
        if (strcmp(apps[i].id, id) == 0) {
            return &apps[i];
        }
    }
    return NULL;
}

int apps_free_kb(void)
{
    size_t total = 0, used = 0;
    esp_littlefs_info("files", &total, &used);
    return (total - used) / 1024;
}

// ---- Changes ----

const char *apps_install(const uint8_t *package, size_t size, const char *expected, const char *etag)
{
    const header_t *header = (const header_t *)package;
    if (size <= sizeof(*header) || !header_is_valid(header, size)) {
        return "This is not an app.";
    }
    if (!is_signed(package, size)) {
        return UNSIGNED;
    }
    manifest_t *manifest = heap_caps_malloc(sizeof(*manifest), MALLOC_CAP_SPIRAM);
    if (manifest == NULL) {
        return "Not enough memory.";
    }
    const char *problem = NULL;
    char path[48];
    if (!parse((const char *)(header + 1), header->json_size, manifest)) {
        problem = "This is not an app.";
    } else if (expected && strcmp(manifest->id, expected) != 0) {
        problem = "This is another app.";
    } else if (!manifest_is_compatible(manifest)) {
        problem = manifest->api > BOX_API ? "It needs a newer system." : "It was made for an older system.";
    }
    char id[sizeof(manifest->id)];
    strlcpy(id, manifest->id, sizeof(id));
    get_path(id, path);
    free(manifest);
    if (problem) {
        return problem;
    }

    FILE *file = fopen(TEMPORARY, "wb");
    bool written = file && fwrite(package, size, 1, file) == 1;
    written = file && fclose(file) == 0 && written;
    if (!written) {
        unlink(TEMPORARY);
        return "Not enough storage.";
    }
    box_lock();
    bool renamed = rename(TEMPORARY, path) == 0; // in one step, so the old version stays if power fails
    if (renamed) {
        packages_remove(id); // it was made of BUI screens before
        packages_save_tag(id, etag);
    }
    scan();
    runtime_refresh();
    box_unlock();
    return renamed ? NULL : "It could not be saved.";
}

void apps_replaced(const char *id)
{
    char path[48];
    get_path(id, path);
    unlink(path);
    scan();
}

void apps_remove(const char *id)
{
    char path[48];
    get_path(id, path);
    box_app_forget(id);
    system_stop_timer(id);
    system_forget(id);
    unlink(path);
    packages_save_tag(id, NULL);
    scan();
    runtime_refresh();
}

uint8_t *apps_read(const char *id, const uint8_t **code, size_t *code_size, cJSON **manifest, const char **problem)
{
    char path[48];
    get_path(id, path);
    struct stat info;
    FILE *file = stat(path, &info) == 0 ? fopen(path, "rb") : NULL;
    *problem = "Try installing it again.";
    if (file == NULL) {
        return NULL;
    }
    uint8_t *package = heap_caps_malloc(info.st_size, MALLOC_CAP_SPIRAM);
    const header_t *header = (const header_t *)package;
    bool valid = package && fread(package, info.st_size, 1, file) == 1 && header_is_valid(header, info.st_size);
    fclose(file);
    if (valid && !is_signed(package, info.st_size)) {
        *problem = UNSIGNED;
        valid = false;
    }
    if (!valid || code_offset(header) + SIGNATURE >= info.st_size) {
        free(package);
        return NULL;
    }
    *code = package + code_offset(header);
    *code_size = info.st_size - SIGNATURE - code_offset(header);
    *manifest = cJSON_ParseWithLength((const char *)(header + 1), header->json_size);
    cJSON_DeleteItemFromObjectCaseSensitive(*manifest, "icon");
    return package;
}
