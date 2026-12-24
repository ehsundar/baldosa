#include "box_private.h"

#include <math.h>
#include "bsp/esp-bsp.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/task.h"

#define SAMPLE_RATE 22050
#define CHUNK       512
#define MAX_NOTES   3

static const char *TAG = "sound";

typedef struct {
    float hz;
    float start;    // seconds
    float half_life; // seconds
} note_t;

static const note_t sounds[][MAX_NOTES] = {
    [BOX_SOUND_TICK] = {{1760, 0, 0.02f}},
    [BOX_SOUND_UP]   = {{784, 0, 0.12f}, {988, 0.14f, 0.12f}, {1319, 0.28f, 0.25f}},
    [BOX_SOUND_NOTICE] = {{1568, 0, 0.1f}, {2093, 0.12f, 0.35f}},
    [BOX_SOUND_DOWN] = {{1319, 0, 0.16f}, {1047, 0.2f, 0.16f}, {784, 0.4f, 0.32f}},
};

static QueueHandle_t queue;

// A decaying sine wave made by a two-multiplication filter. Calling sinf() and exp2f() for every
// sample is too slow to keep up with playback.
typedef struct {
    float a, b;       // filter coefficients
    float last, older;
    int wait;         // samples until it starts
} tone_t;

static tone_t tone_start(float hz, float start, float half_life, float level)
{
    float angle = 2 * (float)M_PI * hz / SAMPLE_RATE;
    float decay = exp2f(-1 / (half_life * SAMPLE_RATE));
    return (tone_t){
        .a = 2 * decay * cosf(angle),
        .b = -decay * decay,
        .older = -level * sinf(angle) / decay,
        .wait = start * SAMPLE_RATE,
    };
}

static float tone_next(tone_t *tone)
{
    if (tone->wait > 0) {
        tone->wait--;
        return 0;
    }
    float value = tone->last;
    tone->last = tone->a * value + tone->b * tone->older;
    tone->older = value;
    return value;
}

static void play(esp_codec_dev_handle_t speaker, const note_t *notes)
{
    float length = 0;
    tone_t tones[2 * MAX_NOTES];
    int count = 0;
    for (int i = 0; i < MAX_NOTES && notes[i].hz > 0; i++) {
        // The quiet octave on top makes it sound a little like a bell.
        tones[count++] = tone_start(notes[i].hz, notes[i].start, notes[i].half_life, 0.35f);
        tones[count++] = tone_start(2 * notes[i].hz, notes[i].start, notes[i].half_life / 2, 0.09f);
        length = fmaxf(length, notes[i].start + 7 * notes[i].half_life);
    }

    esp_codec_dev_sample_info_t format = {.sample_rate = SAMPLE_RATE, .channel = 1, .bits_per_sample = 16};
    if (esp_codec_dev_open(speaker, &format) != ESP_CODEC_DEV_OK) {
        ESP_LOGE(TAG, "cannot open the speaker");
        return;
    }
    esp_codec_dev_set_out_vol(speaker, box_sound_volume());

    static int16_t buffer[CHUNK];
    int total = length * SAMPLE_RATE + SAMPLE_RATE / 10; // silence at the end flushes the DMA buffers
    for (int done = 0; done < total; done += CHUNK) {
        for (int i = 0; i < CHUNK; i++) {
            float value = 0;
            for (int t = 0; t < count; t++) {
                value += tone_next(&tones[t]);
            }
            buffer[i] = 32767 * fmaxf(-1, fminf(1, value));
        }
        esp_codec_dev_write(speaker, buffer, sizeof(buffer));
    }
    esp_codec_dev_close(speaker); // also switches the amplifier off
}

static void sound_task(void *arg)
{
    esp_codec_dev_handle_t speaker = bsp_audio_codec_speaker_init();
    box_sound_t sound;
    while (xQueueReceive(queue, &sound, portMAX_DELAY)) {
        if (speaker && box_sound_volume() > 0) {
            play(speaker, sounds[sound]);
        }
    }
}

void box_sound_play(box_sound_t sound)
{
    static portMUX_TYPE lock = portMUX_INITIALIZER_UNLOCKED;
    static bool started;
    taskENTER_CRITICAL(&lock);
    bool start = !started;
    started = true;
    taskEXIT_CRITICAL(&lock);
    if (start) {
        queue = xQueueCreate(2, sizeof(box_sound_t));
        xTaskCreate(sound_task, "sound", 4096, NULL, 5, NULL);
    }
    if (queue) {
        xQueueSend(queue, &sound, 0); // when busy, dropping a sound beats playing it late
    }
}

static int volume = -1;

int box_sound_volume(void)
{
    if (volume < 0) {
        volume = box_shared_get_int("volume", 60);
    }
    return volume;
}

void box_sound_set_volume(int percent)
{
    volume = percent;
    box_shared_set_int("volume", percent);
}
