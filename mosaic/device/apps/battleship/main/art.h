// The pictures of Battleship are calculated when it opens, so the app needs no image files. Plain C: test/preview.c shows
// them on a computer. Pixels are 0xAARRGGBB, except for the sky.
#pragma once

#include <stdint.h>

#define ART_SHIP_W  84
#define ART_SHIP_H  92
#define ART_FLAMES  3
#define ART_FLAME_W 40
#define ART_FLAME_H 44
#define ART_SHOT_W  20
#define ART_SHOT_H  44
#define ART_TURNS   18 // pictures of an asteroid that turns once

void art_ship(uint32_t *pixels);
void art_flame(uint32_t *pixels, int number);
void art_shot(uint32_t *pixels);

// An asteroid with this radius on a square of art_rock_side() pixels
int art_rock_side(float radius);
void art_rock(uint32_t *pixels, float radius, int number, float turn);

// One line of 480 pixels in RGB565
void art_sky(uint16_t *line, int y);
