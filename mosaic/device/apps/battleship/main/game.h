// The rules of Battleship, without any display or hardware code. Tested by test/test.c.
//
// A ship at the bottom of the screen dodges asteroids or shoots them. Shots come back with time, but more slowly than
// asteroids arrive, so nobody can shoot them all.
#pragma once

#include <stdbool.h>
#include <stdint.h>

#define GAME_SIZE   480 // pixels, in both directions
#define GAME_SHIP_Y 392
#define GAME_SHIP_R 20  // smaller than it looks, which feels fair
#define GAME_ROCKS  14
#define GAME_SHOTS  6
#define GAME_BLASTS 6
#define GAME_AMMO   12
#define GAME_BOMBS  3
#define GAME_LIVES  3

typedef struct {
    bool on;
    int size;          // 0-2
    float x, y, vx, vy;
    float angle, spin; // turns, and turns per second
} rock_t;

typedef struct {
    bool on;
    float x, y;
} shot_t;

// Something that explodes
typedef struct {
    bool on;
    int size; // of the asteroid, or 3 for the ship
    float x, y, age;
} blast_t;

typedef struct {
    float x, vx;
    int lives, ammo, bombs, destroyed;
    float seconds;
    float safe;    // for so long, nothing can hit the ship
    float bombing; // since a bomb went off, or negative
    bool over;
    rock_t rocks[GAME_ROCKS];
    shot_t shots[GAME_SHOTS];
    blast_t blasts[GAME_BLASTS];
    // Private
    float next_rock, next_ammo, next_bomb;
    uint32_t random;
} game_t;

// What has just happened
enum {
    GAME_FIRED = 1,
    GAME_EMPTY = 2,     // wanted to fire without ammunition
    GAME_BOMBED = 4,
    GAME_DESTROYED = 8, // an asteroid
    GAME_HIT = 16,      // the ship, with lives left
    GAME_OVER = 32,
};

void game_start(game_t *game, uint32_t seed);

// `steer` is -1 (left) to 1. `fire` and `bomb` are true once for each press.
unsigned game_step(game_t *game, float steer, bool fire, bool bomb, float dt);

int game_score(const game_t *game);
float game_rock_radius(int size);
