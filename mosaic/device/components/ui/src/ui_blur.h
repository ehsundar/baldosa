// Internal to the UI kit
#pragma once

#include "lvgl.h"

// Blur what is behind `obj`, up to its rounded corners, before its own background is drawn.
// With a `scroller`, only while that is scrolled away from its top, to save time.
void ui_blur_behind(lv_obj_t *obj, lv_obj_t *scroller);
