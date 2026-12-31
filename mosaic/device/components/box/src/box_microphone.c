// How loud it is: every piece of 50 ms becomes one number, and nothing else is kept. Unless an app records, which it does
// into memory, with half the samples and 8 bits each (µ-law), as on the telephone. Every browser plays that.
#include "box_private.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "bsp/esp-bsp.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
#include "freertos/semphr.h"
#include "freertos/task.h"

#define SAMPLE_RATE 22050 // the same as the speaker's: they share a clock
#define PIECE       (SAMPLE_RATE / 20)
#define QUIET_DB    -60.0f // of full scale: level 0
#define LOUD_DB     -10.0f // level 100
#define LOUD        65     // an event, once it was below...
#define NOT_LOUD    45

static const char *TAG = "microphone";
static volatile bool listening;
static volatile int level;
static float decibels;
static TaskHandle_t task;

// ---- Recording ----

#define RECORD_RATE  (SAMPLE_RATE / 2)
#define RECORD_MAX_S 60
#define HEADER       46
#define SKIP         (RECORD_RATE / 10) // the click of the button

static SemaphoreHandle_t record_mutex; // between its task and the app
static uint8_t *record; // the file, or NULL
static int recorded, record_max; // samples
static volatile bool recording;

static box_hear_cb_t hearing; // protected by record_mutex

// G.711
static uint8_t to_mu_law(int sample)
{
    int sign = sample < 0 ? 0x80 : 0, exponent = 7;
    sample = LV_MIN(LV_ABS(sample), 32635) + 132;
    for (int mask = 0x4000; exponent > 0 && !(sample & mask); mask >>= 1) {
        exponent--;
    }
    return ~(sign | exponent << 4 | (sample >> (exponent + 3) & 0x0F));
}

static void keep(const int16_t *samples, int count)
{
    if (!recording) {
        return;
    }
    for (int i = 0; i + 1 < count && recorded < record_max; i += 2) {
        record[HEADER + recorded++] = to_mu_law((samples[i] + samples[i + 1]) / 2 * 2); // speech is quiet here
    }
}

static void put_number(uint8_t *at, uint32_t value, int bytes)
{
    for (int i = 0; i < bytes; i++) {
        at[i] = value >> 8 * i;
    }
}

static void write_header(uint8_t *file, int samples)
{
    memcpy(file, "RIFF....WAVEfmt ", 16);
    put_number(file + 4, HEADER - 8 + samples, 4);
    put_number(file + 16, 18, 4); // length of this part
    put_number(file + 20, 7, 2);  // µ-law
    put_number(file + 22, 1, 2);  // channel
    put_number(file + 24, RECORD_RATE, 4);
    put_number(file + 28, RECORD_RATE, 4); // bytes per second
    put_number(file + 32, 1, 2);
    put_number(file + 34, 8, 2); // bits
    put_number(file + 36, 0, 2);
    memcpy(file + 38, "data", 4);
    put_number(file + 42, samples, 4);
}

int box_record_ms(void) { return recording ? recorded * 1000LL / RECORD_RATE : 0; }

static void pass_on(const int16_t *samples)
{
    static uint8_t sound[PIECE];
    if (hearing) {
        for (int i = 0; i < PIECE; i++) {
            sound[i] = to_mu_law(samples[i] * 2); // speech is quiet here
        }
        hearing(sound, decibels);
    }
}

static int level_of(const int16_t *samples, int count)
{
    float sum = 0, squares = 0;
    for (int i = 0; i < count; i++) {
        sum += samples[i];
        squares += (float)samples[i] * samples[i];
    }
    float mean = sum / count, power = squares / count - mean * mean;
    decibels = 10 * log10f(fmaxf(power, 1) / (32768.0f * 32768.0f));
    return LV_CLAMP(0, (int)(100 * (decibels - QUIET_DB) / (LOUD_DB - QUIET_DB)), 100);
}

static void microphone_task(void *unused)
{
    int16_t samples[PIECE];
    esp_codec_dev_handle_t microphone = bsp_audio_codec_microphone_init();
    esp_codec_dev_sample_info_t format = {.sample_rate = SAMPLE_RATE, .channel = 1, .bits_per_sample = 16};
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        if (!listening) {
            continue;
        }
        if (microphone == NULL || esp_codec_dev_open(microphone, &format) != ESP_CODEC_DEV_OK) {
            ESP_LOGE(TAG, "cannot open it");
            continue;
        }
        esp_codec_dev_set_in_gain(microphone, 30);
        bool armed = false; // not by the click of switching it on
        while (listening) {
            if (esp_codec_dev_read(microphone, samples, sizeof(samples)) != ESP_CODEC_DEV_OK) {
                vTaskDelay(pdMS_TO_TICKS(50));
                continue;
            }
            int heard = level_of(samples, PIECE);
            xSemaphoreTake(record_mutex, portMAX_DELAY);
            keep(samples, PIECE);
            pass_on(samples);
            xSemaphoreGive(record_mutex);
            level = box_sound_is_playing() ? 0 : heard;
            if (level >= LOUD && armed) {
                armed = false;
                box_event_post(BOX_EVENT_LOUD);
            }
            armed = armed || level < NOT_LOUD;
        }
        level = 0;
        esp_codec_dev_close(microphone);
    }
}


static bool wanted; // by box_microphone_listen()

static void switch_on(bool on)
{
    listening = on;
    if (on && task == NULL) {
        record_mutex = xSemaphoreCreateMutex();
        xTaskCreateWithCaps(microphone_task, "microphone", 8192, NULL, 3, &task, MALLOC_CAP_SPIRAM);
    }
    if (on && task) {
        xTaskNotifyGive(task);
    }
}

void box_microphone_listen(bool on)
{
    wanted = on;
    if (on ? !listening : !recording && !hearing) {
        switch_on(on);
    }
}

static uint8_t *take_record(void)
{
    if (record_mutex) {
        xSemaphoreTake(record_mutex, portMAX_DELAY);
    }
    uint8_t *file = record;
    record = NULL;
    recording = false;
    if (record_mutex) {
        xSemaphoreGive(record_mutex);
    }
    if (!wanted && !hearing && listening) {
        switch_on(false);
    }
    return file;
}

bool box_record_start(int max_seconds)
{
    free(take_record());
    record_max = LV_CLAMP(1, max_seconds, RECORD_MAX_S) * RECORD_RATE;
    record = heap_caps_malloc(HEADER + record_max, MALLOC_CAP_SPIRAM);
    if (record == NULL) {
        return false;
    }
    recorded = 0;
    recording = true;
    if (!listening) {
        switch_on(true);
    }
    return true;
}

void *box_record_stop(size_t *size)
{
    uint8_t *file = take_record();
    int samples = recorded - SKIP;
    if (file == NULL || samples < RECORD_RATE / 2) { // too short to be anything
        free(file);
        return NULL;
    }
    memmove(file + HEADER, file + HEADER + SKIP, samples);
    write_header(file, samples);
    *size = HEADER + samples;
    return file;
}

void box_microphone_hear(box_hear_cb_t hear)
{
    if (hear && !listening) {
        switch_on(true); // makes the mutex
    }
    if (record_mutex) {
        xSemaphoreTake(record_mutex, portMAX_DELAY);
        hearing = hear;
        xSemaphoreGive(record_mutex);
    }
    if (!hear && !wanted && !recording && listening) {
        switch_on(false);
    }
}

void box_record_drop(void) { free(take_record()); }

int box_microphone_level(void)
{
    return level;
}

bool box_has(box_part_t part)
{
    return part == BOX_PART_MICROPHONE || (part == BOX_PART_MOTION && box_motion_is_there());
}

void box_microphone_print(void)
{
    printf("microphone %s, %.1f dB, level %d\n", listening ? "on" : "off", decibels, level);
}
