// Services that the system offers to apps. See docs/system.md.
//
// Apps run in the LVGL task. Everything here and in ui.h can be called from app_main() and from any
// callback, but none of them may block.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#include "ui.h"

#ifdef __cplusplus
extern "C" {
#endif

// Version of everything apps can use: this file, ui.h and LVGL. Packages record the version they
// were built with. Add 1 whenever something is added, so that older systems refuse newer apps.
// After an incompatible change, such as a removed function, a changed struct or another LVGL
// version, also set BOX_API_OLDEST to the new number: all older apps then need to be rebuilt.
#define BOX_API        10
#define BOX_API_OLDEST 1

// ---- Start -----------------------------------------------------------------------------------

// Every app defines this. It must call ui_nav_root() and return. When the user leaves the app, its
// screens and LVGL timers are deleted, and then its code and variables are gone.
void app_main(void);

// Called once when the user leaves the app, after its screens are gone. Free memory from malloc() here: nothing else does.
void box_close_set(void (*on_close)(void));

// Leave the app, as the user does by swiping up. A moment later, so return as usual.
void box_app_close(void);

// ---- Storage: values that survive a restart, separate for every app ---------------------------

// Keys have at most 15 characters. Writing takes a few milliseconds, so do not do it continuously,
// for example while a slider moves.
int box_store_get_int(const char *key, int fallback);
void box_store_set_int(const char *key, int value);

// Returns false, and leaves `data` alone, if nothing of exactly this size is stored.
bool box_store_get_blob(const char *key, void *data, size_t size);
void box_store_set_blob(const char *key, const void *data, size_t size);

// ---- Files: levels, pictures, saved games. Every app has its own folder ------------------------

// Names are like "levels/1.bin": a-z, A-Z, 0-9 and _ - . /, at most 63 characters. Folders are made as needed. A name
// that starts with "card/" is on the SD card, everything else in the device: about 9 MB for all apps together.
// Files in the device are deleted with the app, those on the card stay. Reading and writing blocks, and writing stops
// all drawing for a moment: do it between levels, not in every frame.

// The whole file, with a zero behind it, or NULL. Free it with free(). `size` may be NULL.
void *box_file_load(const char *name, size_t *size);

// Replace the whole file in one step: without power in the middle, the old one is still there.
bool box_file_save(const char *name, const void *data, size_t size);

// For more than fits in memory, as fopen(). Use fread(), fwrite(), fseek() and fclose() with it, and close it before the app ends.
FILE *box_file_open(const char *name, const char *mode);

bool box_file_delete(const char *name);

// Calls `on_file` for each file in a folder, "" for the app's own, or "card". Returns how many there were.
int box_file_list(const char *folder, void (*on_file)(const char *name, size_t size, void *user_data), void *user_data);

// Is there an SD card (FAT32)? Looks for one if there was none, which can take a moment.
bool box_card_is_there(void);

// ---- Sound -----------------------------------------------------------------------------------

typedef enum {
    BOX_SOUND_TICK,  // short, for feedback
    BOX_SOUND_UP,    // rising chime: begin, success
    BOX_SOUND_DOWN,  // falling chime: finished, time to rest
    BOX_SOUND_NOTICE, // two quick high notes: there is news
} box_sound_t;

// Plays in the background at the user's volume.
void box_sound_play(box_sound_t sound);

// A melody of up to 32 notes: "C5 E5 G5:2 - A#4". A number after ":" makes it that many times longer, "-" is a rest.
// `ms` is the length of a simple note. It replaces a melody that is still playing.
void box_sound_notes(const char *notes, int ms);

// ---- Clock: local time, kept by the RTC chip while the board has power -------------------------

// False until the time has been set by the user or by `./dev time`.
bool box_clock_is_set(void);
struct tm box_clock_now(void);
void box_clock_set(struct tm local);

// Days since 1970 in local time. Handy as a key for per-day records.
int box_clock_day(void);

// Seconds since 1970 in UTC, or 0 if the device does not know its time zone.
int64_t box_clock_utc(void);

// ---- Screen: dims after 30 s without touch, switches off after 2 min ---------------------------

// While true, the screen only dims and never switches off, and nor does the device. The setting Always On does the
// same for every app.
// Use it while something on the screen is worth watching.
void box_screen_keep_on(bool keep_on);

// Back to full brightness, for example because something needs attention.
void box_screen_wake(void);

// Switch it off until it is touched or a button is pressed.
void box_screen_sleep(void);
bool box_screen_is_on(void);

// ---- KEY button on the case, marked + ----------------------------------------------------------

typedef void (*box_key_cb_t)(void);

// Either may be NULL. Holding for 0.6 s counts as a long press. With both NULL, the system decides.
void box_key_set(box_key_cb_t on_click, box_key_cb_t on_long_press);

// Is it held down right now? For games. Presses of + also go to box_key_set(); the power button cannot be read.
typedef enum { BOX_KEY_PLUS, BOX_KEY_MINUS, BOX_KEY_POWER } box_key_t;
bool box_key_is_down(box_key_t key);

// ---- Events: something happened to the device -------------------------------------------------

typedef enum {
    BOX_EVENT_TURNED,       // by a quarter or half; box_motion_turned() says which way
    BOX_EVENT_SHAKEN,
    BOX_EVENT_FACE_DOWN,
    BOX_EVENT_FACE_UP,      // after having been face down
    BOX_EVENT_LOUD,         // a loud noise, while box_microphone_listen() is on
    BOX_EVENT_PLUGGED_IN,   // power from USB
    BOX_EVENT_UNPLUGGED,
    BOX_EVENT_BATTERY_LOW,  // 15% left, and no cable
    BOX_EVENT_ONLINE,       // the server can be reached again
    BOX_EVENT_OFFLINE,
    BOX_EVENT_SCREEN_ON,
    BOX_EVENT_SCREEN_OFF,
} box_event_t;

typedef void (*box_event_cb_t)(box_event_t event);

// One handler for the whole app, called in the LVGL task until the user leaves the app.
void box_event_set(box_event_cb_t on_event);

// As far as is known: the system only tries now and then, on the battery every few minutes.
bool box_is_online(void);

// Other devices may lack some of these. Their functions then do nothing, and their events never come.
typedef enum { BOX_PART_MOTION, BOX_PART_MICROPHONE } box_part_t;
bool box_has(box_part_t part);

// ---- Alarms: tell the user something later, also after the app was closed ------------------------

// Shows a card with a sound, and wakes the screen. Up to 8 for each app. A restart of the device forgets them.
void box_alarm_add(int64_t in_ms, const char *title, const char *text, box_sound_t sound);

// Forget the app's alarms, for example to set new ones. One that is due right now still rings.
void box_alarm_clear(void);

// ---- Screens written in JSON --------------------------------------------------------------------

// `screens` in app.json are pages as in docs/apps.md. They show values that the app puts in, and their buttons call it:
// an action "app.start" arrives as "start". See docs/modules.md.
typedef struct box_values box_values_t;

typedef struct {
    void (*fill)(box_values_t *values); // before a screen is drawn: every second, and after box_screens_refresh()
    void (*on_action)(const char *name, const box_values_t *params); // `params` has a form's values
} box_screens_t;

// Shows the screen "/". Call it in app_main() instead of ui_nav_root().
void box_screens_open(const box_screens_t *screens);
void box_screens_refresh(void);

void box_put_int(box_values_t *values, const char *key, int value);
void box_put_bool(box_values_t *values, const char *key, bool value);
void box_put_text(box_values_t *values, const char *key, const char *text);

// For "$each": box_put_list() once, then box_add_item() for every entry, which is filled like `values`.
box_values_t *box_put_list(box_values_t *values, const char *key);
box_values_t *box_add_item(box_values_t *list);

// Values inside, shown as {{key.name}}
box_values_t *box_put_values(box_values_t *values, const char *key);

// `fallback` if there is no such value
int box_get_int(const box_values_t *values, const char *key, int fallback);
bool box_get_bool(const box_values_t *values, const char *key, bool fallback);
const char *box_get_text(const box_values_t *values, const char *key); // empty if there is none

// An object or a list inside, or NULL. In `fill`, "route" has the parts of a route such as "/task/:task".
const box_values_t *box_get_values(const box_values_t *values, const char *key);

// The entries of a list, one after the other, then NULL. For an entry that is only a number or a text, `key` is NULL above.
const box_values_t *box_get_first(const box_values_t *list);
const box_values_t *box_get_next(const box_values_t *entry);

// Values of your own, such as for a server or a file. The text is JSON, to be freed with free().
box_values_t *box_values_new(void);
void box_values_free(box_values_t *values);
char *box_values_write(const box_values_t *values);
box_values_t *box_values_read(const char *json); // NULL if it is not JSON

// ---- Servers of the platform ---------------------------------------------------------------------

// Ask an app's server as the owner of the device: a path like "/todos/api/v1/device/board". With a `body`, which is taken
// over, it is a POST. `on_answer` is called in the LVGL task, but not once the app was closed. `status` is 0 if the server
// could not be reached, and 409 if the device has no owner. Returns false if it cannot even be tried.
typedef void (*box_answer_cb_t)(int status, const box_values_t *answer, void *user_data);
bool box_server_ask(const char *path, box_values_t *body, box_answer_cb_t on_answer, void *user_data);

// The same with a file, which is taken over and freed. `type` is a constant such as "audio/wav".
bool box_server_send(const char *path, void *data, size_t size, const char *type, box_answer_cb_t on_answer, void *user_data);

// ---- Public files of the platform ---------------------------------------------------------------

// What everybody may read, by its path in the public bucket, such as "tiles/world.json". Needs no owner. Not for an app's
// own files: use box_file_load(). Answers come as above: `status` is 0 without a network and 404 if there is no such file.
bool box_public_ask(const char *path, box_answer_cb_t on_answer, void *user_data);

// A picture (WebP), cropped to a square and scaled to `side` pixels (at most 480). `pixels` are RGB565, row by row, and
// yours to free() with status 200. Otherwise NULL, with status 415 if it is not such a picture.
typedef void (*box_picture_cb_t)(int status, uint16_t *pixels, void *user_data);
bool box_public_picture(const char *path, int side, box_picture_cb_t on_picture, void *user_data);

// ---- Motion -----------------------------------------------------------------------------------

typedef struct {
    float x, y, z;    // acceleration in g: right, up and towards the viewer, as the screen is turned now. At rest, 1 g points up
    float gx, gy, gz; // turning speed around the same axes in degrees per second, counterclockwise
} box_motion_t;

// The latest measurement, at most 20 ms old. Cheap enough for every frame.
box_motion_t box_motion_read(void);

// Which edge is up: 0 the top one, then counterclockwise: 1 the right, 2 the bottom, 3 the left.
int box_motion_quarter(void);
bool box_motion_is_face_down(void);

// The last turn: 1 counterclockwise, -1 clockwise, 2 half a turn.
int box_motion_turned(void);

// The picture turns with the device, unless the user has switched that off. A game that is steered by tilting stops it here.
void box_screen_lock_turn(bool lock);

// ---- Microphone --------------------------------------------------------------------------------

// Only measures how loud it is. Off again when the user leaves the app.
void box_microphone_listen(bool on);

// Record what is heard, for as long as the user wants it: say so on the screen, and stop when they let go. At most
// `max_seconds` (60). It is off again when the user leaves the app, and then nothing is kept.
bool box_record_start(int max_seconds);
int box_record_ms(void); // so far, or 0 while nothing is recorded

// The recording as a WAV file (11 kHz, 8 bits, 11 KB a second), to be freed with free(). NULL if there was none.
void *box_record_stop(size_t *size);

// 0-100, a silent room to shouting. 0 while the device itself plays a sound.
int box_microphone_level(void);

// ---- Battery -----------------------------------------------------------------------------------

typedef struct {
    bool present;
    bool charging;
    int percent;
} box_battery_t;

box_battery_t box_battery_read(void);

// Is there power from USB?
bool box_power_is_external(void);

// ---- Account ------------------------------------------------------------------------------------

// The name of the person this device belongs to, or an empty text if it is not paired.
const char *box_owner(void);

// ---- Settings ---------------------------------------------------------------------------------

// Add the settings all apps share to a page: volume, brightness, Always On, time, date, battery.
// They are saved once for all apps.
void box_settings_add(lv_obj_t *page);

// ---- Console: control the app from the Mac with ./dev send -------------------------------------

// `args` is the text after the command name, possibly empty. printf() output reaches the Mac.
typedef void (*box_command_cb_t)(const char *args);

void box_console_add(const char *name, box_command_cb_t callback);

#ifdef __cplusplus
}
#endif
