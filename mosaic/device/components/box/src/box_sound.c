#include "box_private.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>
#include "bsp/esp-bsp.h"
#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/task.h"

#define SAMPLE_RATE 22050
#define CHUNK       512
#define MAX_NOTES   32
#define MAX_TONES   16 // that sound at the same time, two for each note
#define AFTER_MS    300 // the room goes on sounding

static const char *TAG = "sound";

typedef struct {
    float hz;
    float start;    // seconds
    float half_life; // seconds
} note_t;

// Ends with a note of 0 Hz, or is full
typedef struct {
    note_t notes[MAX_NOTES];
    bool melody; // stops when something else is to be played
} tune_t;

static const note_t sounds[][4] = {
    [BOX_SOUND_TICK] = {{1760, 0, 0.02f}},
    [BOX_SOUND_UP]   = {{784, 0, 0.12f}, {988, 0.14f, 0.12f}, {1319, 0.28f, 0.25f}},
    [BOX_SOUND_NOTICE] = {{1568, 0, 0.1f}, {2093, 0.12f, 0.35f}},
    [BOX_SOUND_DOWN] = {{1319, 0, 0.16f}, {1047, 0.2f, 0.16f}, {784, 0.4f, 0.32f}},
};

static QueueHandle_t queue;
static volatile bool playing;
static volatile uint32_t ended_at;

// A decaying sine wave made by a two-multiplication filter. Calling sinf() and exp2f() for every
// sample is too slow to keep up with playback.
typedef struct {
    float a, b;       // filter coefficients
    float last, older;
    int wait;         // samples until it starts
    int left;         // samples until it cannot be heard any more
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
        .left = 7 * half_life * SAMPLE_RATE,
    };
}

static float tone_next(tone_t *tone)
{
    if (tone->wait > 0) {
        tone->wait--;
        return 0;
    }
    tone->left--;
    float value = tone->last;
    tone->last = tone->a * value + tone->b * tone->older;
    tone->older = value;
    return value;
}

static void play(esp_codec_dev_handle_t speaker, const tune_t *tune)
{
    float length = 0;
    for (int i = 0; i < MAX_NOTES && tune->notes[i].hz > 0; i++) {
        length = fmaxf(length, tune->notes[i].start + 7 * tune->notes[i].half_life);
    }

    esp_codec_dev_sample_info_t format = {.sample_rate = SAMPLE_RATE, .channel = 1, .bits_per_sample = 16};
    if (esp_codec_dev_open(speaker, &format) != ESP_CODEC_DEV_OK) {
        ESP_LOGE(TAG, "cannot open the speaker");
        return;
    }
    esp_codec_dev_set_out_vol(speaker, box_sound_volume());

    static int16_t buffer[CHUNK];
    tone_t tones[MAX_TONES];
    int count = 0, next = 0;
    int total = length * SAMPLE_RATE + SAMPLE_RATE / 10; // silence at the end flushes the DMA buffers
    for (int done = 0; done < total && !(tune->melody && uxQueueMessagesWaiting(queue)); done += CHUNK) {
        for (int t = count - 1; t >= 0; t--) {
            if (tones[t].left <= 0) {
                tones[t] = tones[--count];
            }
        }
        for (; next < MAX_NOTES && tune->notes[next].hz > 0; next++) {
            const note_t *note = &tune->notes[next];
            float start = note->start - (float)done / SAMPLE_RATE;
            if (start * SAMPLE_RATE >= CHUNK || count + 2 > MAX_TONES) {
                break;
            }
            // The quiet octave on top makes it sound a little like a bell.
            tones[count++] = tone_start(note->hz, fmaxf(start, 0), note->half_life, 0.35f);
            tones[count++] = tone_start(2 * note->hz, fmaxf(start, 0), note->half_life / 2, 0.09f);
        }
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
    static tune_t tune;
    esp_codec_dev_handle_t speaker = bsp_audio_codec_speaker_init();
    while (xQueueReceive(queue, &tune, portMAX_DELAY)) {
        if (speaker && box_sound_volume() > 0) {
            playing = true;
            play(speaker, &tune);
            ended_at = lv_tick_get();
            playing = false;
        }
    }
}

bool box_sound_is_playing(void)
{
    return playing || (ended_at && lv_tick_elaps(ended_at) < AFTER_MS);
}

static void send(const tune_t *tune)
{
    static portMUX_TYPE lock = portMUX_INITIALIZER_UNLOCKED;
    static bool started;
    taskENTER_CRITICAL(&lock);
    bool start = !started;
    started = true;
    taskEXIT_CRITICAL(&lock);
    if (start) {
        queue = xQueueCreate(2, sizeof(tune_t));
        xTaskCreate(sound_task, "sound", 4096, NULL, 5, NULL);
    }
    if (queue) {
        xQueueSend(queue, tune, 0); // when busy, dropping a sound beats playing it late
    }
}

void box_sound_play(box_sound_t sound)
{
    tune_t tune = {0};
    memcpy(tune.notes, sounds[sound], sizeof(sounds[sound]));
    send(&tune);
}

// "A#4" in hertz, or 0 if it is not a note. Moves `text` behind it.
static float read_note(const char **text)
{
    static const int8_t steps[] = {['A'] = 9, ['B'] = 11, ['C'] = 0, ['D'] = 2, ['E'] = 4, ['F'] = 5, ['G'] = 7};
    const char *at = *text;
    if (*at < 'A' || *at > 'G') {
        return 0;
    }
    int step = steps[(int)*at++];
    if (*at == '#' || *at == 'b') {
        step += *at++ == '#' ? 1 : -1;
    }
    if (*at < '1' || *at > '8') {
        return 0;
    }
    step += 12 * (*at++ - '4') - 9; // from the A of 440 Hz
    *text = at;
    return 440 * exp2f(step / 12.0f);
}

void box_sound_notes(const char *notes, int ms)
{
    tune_t tune = {.melody = true};
    float start = 0, unit = LV_CLAMP(20, ms, 2000) / 1000.0f;
    for (int count = 0; count < MAX_NOTES;) {
        notes += strspn(notes, " ");
        if (*notes == '\0') {
            break;
        }
        float hz = 0;
        if (*notes == '-') {
            notes++;
        } else if ((hz = read_note(&notes)) == 0) {
            ESP_LOGE(TAG, "not a note: %.8s", notes);
            break;
        }
        int times = 1;
        if (*notes == ':') {
            char *end;
            times = LV_CLAMP(1, strtol(notes + 1, &end, 10), 32);
            notes = end;
        }
        if (hz > 0) {
            tune.notes[count++] = (note_t){hz, start, unit * times / 2};
        }
        start += unit * times;
    }
    send(&tune);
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
