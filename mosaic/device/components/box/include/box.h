// Services of the boxed board that every app needs. See docs/system.md.
//
// Unless noted otherwise, call these with the LVGL lock held, as in ui.h. Callbacks run in the
// LVGL task, so they may use LVGL freely but must not block.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <time.h>
#include "ui.h"

#ifdef __cplusplus
extern "C" {
#endif

// ---- Start -----------------------------------------------------------------------------------

// Start the display, UI kit and all services below. Call first in app_main(), without the lock.
void box_start(void);

// The LVGL lock, for code outside LVGL callbacks. Can be nested.
void box_lock(void);
void box_unlock(void);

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
} box_sound_t;

// Plays in the background at the user's volume. Safe from any task, with or without the lock.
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

// ---- KEY button on the case --------------------------------------------------------------------

typedef void (*box_key_cb_t)(void);

// Either may be NULL. Holding for 0.6 s counts as a long press.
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
