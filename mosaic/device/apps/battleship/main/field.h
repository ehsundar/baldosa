// Draws the game. Only what has moved is drawn again, because LVGL draws without the help of a graphics chip.
#pragma once

#include "box.h"
#include "game.h"

// The pictures are calculated in small steps, before the first game. Call until field_is_ready().
void field_prepare(void);
bool field_is_ready(void);
int field_prepared(void); // percent
void field_free(void);

lv_obj_t *field_create(lv_obj_t *parent, const game_t *game);

// After each step of the game
void field_update(const game_t *game, float dt);
