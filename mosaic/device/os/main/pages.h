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

// Rounded app icons. `picture` has ICON_SIZE x ICON_SIZE opacities and is copied.
lv_obj_t *tile_create(lv_obj_t *parent, int size, lv_color_t color, const uint8_t *picture);
lv_obj_t *tile_create_symbol(lv_obj_t *parent, int size, lv_color_t color, const char *icon);
