#pragma once

#include "driver/i2c_master.h"
#include "box.h"

// Settings shared by all apps
int box_shared_get_int(const char *key, int fallback);
void box_shared_set_int(const char *key, int value);

void box_store_init(void);
void box_store_forget(void); // delete everything this app has stored
void box_clock_init(void);
void box_screen_init(void);
void box_key_init(void);
void box_battery_init(void);
void box_console_init(void);

int box_sound_volume(void);
void box_sound_set_volume(int percent);
int box_screen_brightness(void);
void box_screen_set_brightness(int percent, bool save);
bool box_screen_always_on(void);
void box_screen_set_always_on(bool on);
void box_key_simulate(bool long_press);

// Chips on the shared I2C bus
i2c_master_dev_handle_t box_i2c_open(uint8_t address);
bool box_i2c_read(i2c_master_dev_handle_t device, uint8_t reg, uint8_t *data, size_t size);
bool box_i2c_write(i2c_master_dev_handle_t device, uint8_t reg, const uint8_t *data, size_t size);
