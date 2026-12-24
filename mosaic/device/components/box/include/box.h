// Services that the system offers to apps. See docs/system.md.
//
// Apps run in the LVGL task. Everything here and in ui.h can be called from app_main() and from any
// callback, but none of them may block.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <time.h>
#include "ui.h"

#ifdef __cplusplus
extern "C" {
#endif

// Version of everything apps can use: this file, ui.h and LVGL. Packages record the version they
// were built with. Add 1 whenever something is added, so that older systems refuse newer apps.
// After an incompatible change, such as a removed function, a changed struct or another LVGL
// version, also set BOX_API_OLDEST to the new number: all older apps then need to be rebuilt.
#define BOX_API        6
#define BOX_API_OLDEST 1

// ---- Start -----------------------------------------------------------------------------------

// Every app defines this. It must call ui_nav_root() and return. When the user leaves the app, its
// screens and LVGL timers are deleted, and then its code and variables are gone.
void app_main(void);

// ---- Storage: values that survive a restart, separate for every app ---------------------------

// Keys have at most 15 characters. Writing takes a few milliseconds, so do not do it continuously,
// for example while a slider moves.
int box_store_get_int(const char *key, int fallback);
void box_store_set_int(const char *key, int value);

// Returns false, and leaves `data` alone, if nothing of exactly this size is stored.
bool box_store_get_blob(const char *key, void *data, size_t size);
void box_store_set_blob(const char *key, const void *data, size_t size);

// ---- Sound -----------------------------------------------------------------------------------

typedef enum {
    BOX_SOUND_TICK,  // short, for feedback
    BOX_SOUND_UP,    // rising chime: begin, success
    BOX_SOUND_DOWN,  // falling chime: finished, time to rest
    BOX_SOUND_NOTICE, // two quick high notes: there is news
} box_sound_t;

// Plays in the background at the user's volume.
void box_sound_play(box_sound_t sound);

// ---- Clock: local time, kept by the RTC chip while the board has power -------------------------

// False until the time has been set by the user or by `./dev time`.
bool box_clock_is_set(void);
struct tm box_clock_now(void);
void box_clock_set(struct tm local);

// Days since 1970 in local time. Handy as a key for per-day records.
int box_clock_day(void);

// ---- Screen: dims after 30 s without touch, switches off after 2 min ---------------------------

// While true, the screen only dims and never switches off (unless the user disabled Always On).
// Use it while something on the screen is worth watching.
void box_screen_keep_on(bool keep_on);

// Back to full brightness, for example because something needs attention.
void box_screen_wake(void);

// ---- KEY button on the case, marked + ----------------------------------------------------------

typedef void (*box_key_cb_t)(void);

// Either may be NULL. Holding for 0.6 s counts as a long press. With both NULL, the system decides.
void box_key_set(box_key_cb_t on_click, box_key_cb_t on_long_press);

// ---- Battery -----------------------------------------------------------------------------------

typedef struct {
    bool present;
    bool charging;
    int percent;
} box_battery_t;

box_battery_t box_battery_read(void);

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
