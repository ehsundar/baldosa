// Native modules read what everybody may read: files of the public bucket, and pictures in it (box_public_ask() in box.h).
#include <stdlib.h>
#include <string.h>
#include "box_system.h"
#include "cJSON.h"
#include "esp_heap_caps.h"
#include "loader.h"
#include "net.h"
#include "webp/decode.h"

#define FILE_MAX       (512 * 1024)
#define FIRST_PIECE    (16 * 1024)
#define SIDE_MAX       480
#define PICTURE_PIXELS (2048 * 2048) // before it is scaled down
#define NOT_A_PICTURE  415
#define PACKAGES       "/mosaic/apps" // where the bucket has our apps, behind its own address

typedef struct {
    unsigned module; // that asked
    char path[160];
    int side; // of a picture, or 0
    box_answer_cb_t on_answer;
    box_picture_cb_t on_picture;
    void *user_data;
} ask_t;

typedef struct {
    uint8_t *data; // in PSRAM, with room for a zero at the end
    size_t size, capacity;
} file_t;

static bool on_piece(void *arg, const void *data, size_t size)
{
    file_t *file = arg;
    if (file->size + size > FILE_MAX) {
        return false;
    }
    if (file->size + size + 1 > file->capacity) {
        size_t capacity = LV_MAX(file->size + size + 1, LV_MAX(file->capacity * 2, FIRST_PIECE));
        uint8_t *grown = heap_caps_realloc(file->data, capacity, MALLOC_CAP_SPIRAM);
        if (grown == NULL) {
            return false;
        }
        file->data = grown;
        file->capacity = capacity;
    }
    memcpy(file->data + file->size, data, size);
    file->size += size;
    file->data[file->size] = '\0';
    return true;
}

// The bucket is where the server says that apps are. Without the lock.
static bool find(const char *path, char *url, size_t size)
{
    box_lock();
    box_shared_get_text("packages", url, size, "");
    box_unlock();
    size_t length = strlen(url), end = strlen(PACKAGES);
    if (length < end || strcmp(url + length - end, PACKAGES) != 0) {
        return false; // no server has ever said it
    }
    url[length - end] = '\0';
    return strlcat(url, "/", size) < size && strlcat(url, path, size) < size;
}

static uint16_t *decode(const file_t *file, int side)
{
    WebPDecoderConfig config;
    if (file->data == NULL || !WebPInitDecoderConfig(&config)
        || WebPGetFeatures(file->data, file->size, &config.input) != VP8_STATUS_OK || config.input.has_animation
        || config.input.width * config.input.height > PICTURE_PIXELS) {
        return NULL;
    }
    int width = config.input.width, height = config.input.height, square = LV_MIN(width, height);
    size_t size = side * side * sizeof(uint16_t);
    uint16_t *pixels = heap_caps_malloc(size, MALLOC_CAP_SPIRAM);
    if (pixels == NULL) {
        return NULL;
    }
    config.options.use_cropping = width != height;
    config.options.crop_left = (width - square) / 2;
    config.options.crop_top = (height - square) / 2;
    config.options.crop_width = config.options.crop_height = square;
    config.options.use_scaling = square != side;
    config.options.scaled_width = config.options.scaled_height = side;
    config.output.colorspace = MODE_RGB_565;
    config.output.is_external_memory = 1;
    config.output.u.RGBA = (WebPRGBABuffer){(uint8_t *)pixels, side * sizeof(uint16_t), size};
    VP8StatusCode status = WebPDecode(file->data, file->size, &config);
    WebPFreeDecBuffer(&config.output);
    if (status != VP8_STATUS_OK) {
        free(pixels);
        return NULL;
    }
    return pixels;
}

static bool is_waiting(const ask_t *ask)
{
    box_lock();
    bool waiting = loader_serial() == ask->module;
    box_unlock();
    return waiting;
}

static void ask_job(void *arg)
{
    ask_t *ask = arg;
    char url[224];
    file_t file = {0};
    int status = 0;
    if (is_waiting(ask) && net_join() == NULL && find(ask->path, url, sizeof(url))) {
        net_answer_t answer = net_request(&(net_request_t){.url = url, .receive = on_piece, .arg = &file});
        status = answer.status;
        free(answer.data);
    }
    cJSON *json = NULL;
    uint16_t *pixels = NULL;
    if (status == 200 && ask->on_picture) {
        pixels = decode(&file, ask->side);
        status = pixels ? status : NOT_A_PICTURE;
    } else if (status == 200) {
        json = cJSON_ParseWithLength((const char *)file.data, file.size);
    }
    free(file.data);
    box_lock();
    if (loader_serial() != ask->module) {
        free(pixels);
    } else if (ask->on_picture) {
        ask->on_picture(status, pixels, ask->user_data);
    } else {
        ask->on_answer(status, (const box_values_t *)json, ask->user_data);
    }
    box_unlock();
    cJSON_Delete(json);
    free(ask);
}

static bool start(const char *path, ask_t what)
{
    ask_t *ask = malloc(sizeof(*ask));
    if (ask == NULL) {
        return false;
    }
    *ask = what;
    ask->module = loader_serial();
    if (ask->module && path[0] != '/' && !strstr(path, "..") && strlcpy(ask->path, path, sizeof(ask->path)) < sizeof(ask->path)
        && net_start(ask_job, ask)) {
        return true;
    }
    free(ask);
    return false;
}

bool box_public_ask(const char *path, box_answer_cb_t on_answer, void *user_data)
{
    return start(path, (ask_t){.on_answer = on_answer, .user_data = user_data});
}

bool box_public_picture(const char *path, int side, box_picture_cb_t on_picture, void *user_data)
{
    return side > 0 && side <= SIDE_MAX && start(path, (ask_t){.side = side, .on_picture = on_picture, .user_data = user_data});
}
