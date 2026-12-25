// The pictures that were downloaded, in the sizes they are shown in. The ones that were not seen for longest make room.
#pragma once

#include "wall.h"

picture_t pictures_find(const uuid_t *image, int side); // exactly this size, or else the largest

// Was this one downloaded already, perhaps in vain?
bool pictures_has(const uuid_t *image, int side);

// Takes `pixels` over. NULL remembers that there is no such picture.
void pictures_add(const uuid_t *image, int side, uint16_t *pixels);
void pictures_free(void);
int pictures_kb(void);
