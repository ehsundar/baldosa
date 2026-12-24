// App icons with rounded corners.
#pragma once

#include "manifest.h"
#include "ui.h"

// `icon` has ICON_SIZE x ICON_SIZE RGB565 pixels and is copied. `size` is at most ICON_SIZE.
lv_obj_t *tile_create(lv_obj_t *parent, int size, const uint16_t *icon);
