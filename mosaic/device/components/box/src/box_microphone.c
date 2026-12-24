// How loud it is. Nothing of what is heard is kept: every piece of 50 ms becomes one number.
#include "box_private.h"

#include <math.h>
#include <stdio.h>
#include "bsp/esp-bsp.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/idf_additions.h"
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

void box_microphone_listen(bool on)
{
    listening = on;
    if (on && task == NULL) {
        xTaskCreateWithCaps(microphone_task, "microphone", 8192, NULL, 3, &task, MALLOC_CAP_SPIRAM);
    }
    if (on && task) {
        xTaskNotifyGive(task);
    }
}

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
