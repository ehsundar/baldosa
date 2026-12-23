#pragma once

#include "driver/i2c_master.h"
#include "box_system.h"

#define BOX_DRAW_STACK (16 * 1024) // for tasks that draw. `info` shows how much is left

void box_store_init(void);
void box_store_forget(void); // delete everything the running app has stored
void box_store_select(const char *app); // whose values box_store_* uses, or NULL for none
void box_clock_init(void);
void box_screen_init(void);
void box_key_init(void);
void box_battery_init(void);
void box_console_init(void);
void box_console_forget_app(void); // remove the commands added since box_app_begin()
void box_console_begin_app(void);
void box_home_init(void);
void box_touch_init(void);

int box_sound_volume(void);
void box_sound_set_volume(int percent);
int box_screen_brightness(void);
void box_screen_set_brightness(int percent, bool save);
bool box_screen_is_off(void);
bool box_screen_always_on(void);
void box_screen_set_always_on(bool on);
void box_key_simulate(bool long_press);

// Chips on the shared I2C bus
i2c_master_dev_handle_t box_i2c_open(uint8_t address);
bool box_i2c_read(i2c_master_dev_handle_t device, uint8_t reg, uint8_t *data, size_t size);
bool box_i2c_write(i2c_master_dev_handle_t device, uint8_t reg, const uint8_t *data, size_t size);
