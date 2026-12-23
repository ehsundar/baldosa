// The system's screens. Call with the LVGL lock held.
#pragma once

#include "manifest.h"
#include "ui.h"

lv_obj_t *home_create(void);
void store_page_open(void);
void settings_page_open(void);
void app_page_open(const manifest_t *app); // copies it

// Installed apps or the catalogue have changed. Do not call from an event of an object on these pages.
void pages_refresh(void);
void home_refresh(void);
void store_page_refresh(void);
void settings_page_refresh(void);
void app_page_refresh(void);
void app_page_show_progress(void);

// App icons with rounded corners. `icon` has ICON_SIZE x ICON_SIZE RGB565 pixels and is copied.
// `size` is at most ICON_SIZE.
lv_obj_t *tile_create(lv_obj_t *parent, int size, const uint16_t *icon);

// The system's own icons, from os/main/icons
extern const uint16_t icon_store[] asm("_binary_store_rgb565_start");
extern const uint16_t icon_settings[] asm("_binary_settings_rgb565_start");
