// The name "Baldosa" as on the splash screen, drawn from its curves: a picture of it would take 18 KB of flash,
// the curves take 2 KB. No LVGL here, so that ./dev test os can check it.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define WORDMARK_WIDTH  383
#define WORDMARK_HEIGHT 95
#define WORDMARK_LETTERS 7

// Writes how much of each pixel the name covers, 0-255. Returns false if there is no memory for it.
bool wordmark_draw(uint8_t *mask, int stride);

// The columns of the mask that belong to one letter, from `*left` up to but not including `*right`.
void wordmark_letter(int index, int *left, int *right);
