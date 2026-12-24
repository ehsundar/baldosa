#pragma once

#include "driver/i2c_master.h"
#include "box_system.h"

#define BOX_DRAW_STACK (16 * 1024) // for tasks that draw. `info` shows how much is left

void box_store_init(void);
void box_store_forget(void); // delete everything the running app has stored
void box_store_select(const char *app); // whose values box_store_* uses, or NULL for none
void box_file_select(const char *app);  // whose files box_file_* uses, or NULL for none
void box_file_forget(const char *app);  // delete all it has in the device
void box_file_forget_app(void);        // of the one that is running
void box_clock_init(void);
void box_screen_init(void);
void box_key_init(void);
void box_battery_init(void);
void box_console_init(void);
void box_console_forget_app(void); // remove the commands added since box_app_begin()
void box_console_begin_app(void);
void box_home_init(void);
void box_touch_init(void);
void box_event_init(void);
void box_motion_init(void);
bool box_motion_is_there(void);
void box_motion_simulate(int turns); // counterclockwise quarters
void box_motion_simulate_tilt(int degrees); // to the right, until it is set to 0
void box_motion_print(void);
void box_microphone_print(void);
void box_record_drop(void);

void box_event_emit(box_event_t event); // in the LVGL task
void box_event_post(box_event_t event); // from any other, without the lock: emitted there a moment later
bool box_sound_is_playing(void);        // or was, a moment ago

bool box_screen_is_off(void);
void box_key_simulate(box_key_t key, box_press_t how);
bool box_power_key_pressed(void); // since the last call

// Chips on the shared I2C bus
i2c_master_dev_handle_t box_i2c_open(uint8_t address);
bool box_i2c_read(i2c_master_dev_handle_t device, uint8_t reg, uint8_t *data, size_t size);
bool box_i2c_write(i2c_master_dev_handle_t device, uint8_t reg, const uint8_t *data, size_t size);
