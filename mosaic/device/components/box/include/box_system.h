// Functions for the system firmware in os/. Apps cannot use them: only box.h is exported to apps.
//
// Unless noted otherwise, call these with the LVGL lock held.
#pragma once

#include "box.h"

#ifdef __cplusplus
extern "C" {
#endif

// Start the display, UI kit and all services. Call first, without the lock.
void box_start(void);

// The LVGL lock, for code outside LVGL callbacks. Can be nested.
void box_lock(void);
void box_unlock(void);

// ---- Running apps ------------------------------------------------------------------------------

// Between these, box_store_* uses the app's own values. The end undoes everything the app has set in
// box: KEY button, commands and keeping the screen on.
void box_app_begin(const char *id);
void box_app_end(void);

// Delete everything an app has stored. The app must not be running.
void box_app_forget(const char *id);

// Called when the user swipes up from the bottom edge.
void box_home_set(void (*on_home)(void));

// ---- Buttons on the case ------------------------------------------------------------------------

typedef enum {
    BOX_PRESS_CLICK,
    BOX_PRESS_HOLD,   // after 0.6 s. Never for the power button, where it belongs to the chip
    BOX_PRESS_REPEAT, // every 0.2 s from then on
} box_press_t;

typedef void (*box_press_cb_t)(box_key_t key, box_press_t how);

// Gets every press except those of + while a module uses it (box_key_set()). While the screen is off, a press only
// switches it on.
void box_keys_set(box_press_cb_t callback);

// Milliseconds since the last touch or button.
uint32_t box_screen_idle_ms(void);

// Is there power from USB?
bool box_power_is_external(void);

// Show the bar at the bottom edge that hints at that gesture. It disappears after 3 seconds.
void box_home_show_bar(bool show);

// ---- Settings shared by all apps ----------------------------------------------------------------

int box_shared_get_int(const char *key, int fallback);
void box_shared_set_int(const char *key, int value);
void box_shared_get_text(const char *key, char *text, size_t size, const char *fallback);
void box_shared_set_text(const char *key, const char *text);

int box_sound_volume(void);
void box_sound_set_volume(int percent);
int box_screen_brightness(void);
void box_screen_set_brightness(int percent, bool save);
bool box_screen_always_on(void);
void box_screen_set_always_on(bool on);
bool box_screen_auto_turn(void);
void box_screen_set_auto_turn(bool on);

// Could the server be reached just now? From any task, without the lock.
void box_set_online(bool online);

// Pages with wheels that set the clock.
void box_clock_edit_time(void);
void box_clock_edit_date(void);

// ---- Wi-Fi --------------------------------------------------------------------------------------

#define BOX_WIFI_MAX           6  // saved networks
#define BOX_WIFI_NAME_SIZE     33
#define BOX_WIFI_PASSWORD_SIZE 65

// Replaces the password if the network is already known. Returns false if all places are taken.
bool box_wifi_save(const char *name, const char *password);
bool box_wifi_remove(const char *name);

// Copy the names of the saved networks. Returns how many there are.
int box_wifi_names(char names[BOX_WIFI_MAX][BOX_WIFI_NAME_SIZE]);

// Print the names of the saved networks, never their passwords.
void box_wifi_print(void);

typedef enum {
    BOX_WIFI_CONNECTED,
    BOX_WIFI_NONE_SAVED,
    BOX_WIFI_NOT_IN_RANGE,
    BOX_WIFI_FAILED, // in range, but wrong password or no address
} box_wifi_result_t;

// Join the strongest saved network. Blocks for up to about 20 seconds per network, so call it from a
// task of your own, WITHOUT the lock. Returns at once if already connected.
box_wifi_result_t box_wifi_connect(void);

// Switch the radio off. Also without the lock.
void box_wifi_disconnect(void);

// ---- Console ------------------------------------------------------------------------------------

// Read raw bytes that follow a command. Only for use inside its callback. False on timeout.
bool box_console_read(void *data, size_t size);

#ifdef __cplusplus
}
#endif
