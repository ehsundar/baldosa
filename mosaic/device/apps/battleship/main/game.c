#include "game.h"

#include <math.h>
#include <string.h>

#define SHIP_SPEED  460.0f // pixels per second at full tilt
#define SHIP_FOLLOW 9.0f   // how quickly it gets there
#define SHOT_SPEED  620.0f
#define AMMO_S      1.7f
#define BOMB_S      35.0f
#define SAFE_S      2.0f
#define BLAST_S     0.6f
#define BOMB_BLAST_S 0.5f
#define BLAST_SHIP  3

static const float radii[] = {20, 29, 40};

float game_rock_radius(int size) { return radii[size]; }

static float random_between(game_t *g, float low, float high)
{
    g->random ^= g->random << 13;
    g->random ^= g->random >> 17;
    g->random ^= g->random << 5;
    return low + (high - low) * (g->random >> 8) / (float)(1 << 24);
}

// It never stops getting harder, only more slowly
static float hardness(const game_t *g) { return g->seconds / (g->seconds + 60); } // 0 to 1
static float rock_pause(const game_t *g) { return 1.15f - 0.85f * hardness(g); }
static float rock_speed(const game_t *g) { return 105 + 260 * hardness(g); }

void game_start(game_t *g, uint32_t seed)
{
    *g = (game_t){.x = GAME_SIZE / 2, .lives = GAME_LIVES, .ammo = GAME_AMMO / 2, .bombs = 1, .bombing = -1,
                  .next_rock = 0.8f, .next_ammo = AMMO_S, .next_bomb = BOMB_S, .random = seed ? seed : 1};
}

int game_score(const game_t *g) { return (int)(g->seconds * 10) + 50 * g->destroyed; }

static void explode(game_t *g, float x, float y, int size)
{
    blast_t *place = &g->blasts[0];
    for (int i = 0; i < GAME_BLASTS; i++) {
        if (!g->blasts[i].on) {
            place = &g->blasts[i];
            break;
        }
        place = g->blasts[i].age > place->age ? &g->blasts[i] : place;
    }
    *place = (blast_t){.on = true, .size = size, .x = x, .y = y};
}

static void destroy(game_t *g, rock_t *rock)
{
    rock->on = false;
    g->destroyed++;
    explode(g, rock->x, rock->y, rock->size);
}

static void add_rock(game_t *g)
{
    for (int i = 0; i < GAME_ROCKS; i++) {
        rock_t *rock = &g->rocks[i];
        if (rock->on) {
            continue;
        }
        float kind = random_between(g, 0, 1);
        int size = kind < 0.4f ? 0 : kind < 0.78f ? 1 : 2;
        float r = radii[size], speed = rock_speed(g) * random_between(g, 0.75f, 1.25f) * (1.15f - 0.12f * size);
        // Some come down where the ship is, so that waiting in a corner is no plan
        float x = random_between(g, 0, 1) < 0.3f ? g->x + random_between(g, -40, 40) : random_between(g, r, GAME_SIZE - r);
        *rock = (rock_t){.on = true, .size = size, .x = fmaxf(r, fminf(x, GAME_SIZE - r)), .y = -r - 10, .vy = speed,
                         .vx = random_between(g, -0.18f, 0.18f) * speed, .angle = random_between(g, 0, 1),
                         .spin = random_between(g, -0.35f, 0.35f)};
        return;
    }
}

static bool touches(float x1, float y1, float x2, float y2, float distance)
{
    return (x1 - x2) * (x1 - x2) + (y1 - y2) * (y1 - y2) < distance * distance;
}

static void move_ship(game_t *g, float steer, float dt)
{
    float wanted = fmaxf(-1, fminf(steer, 1)) * SHIP_SPEED;
    g->vx += (wanted - g->vx) * fminf(1, SHIP_FOLLOW * dt);
    g->x += g->vx * dt;
    if (g->x < 34 || g->x > GAME_SIZE - 34) {
        g->x = g->x < 34 ? 34 : GAME_SIZE - 34;
        g->vx = 0;
    }
    g->safe = fmaxf(0, g->safe - dt);
}

static unsigned use_weapons(game_t *g, bool fire, bool bomb)
{
    unsigned happened = 0;
    for (int i = 0; fire && i < GAME_SHOTS; i++) {
        if (g->ammo == 0) {
            happened |= GAME_EMPTY;
            break;
        }
        if (!g->shots[i].on) {
            g->shots[i] = (shot_t){true, g->x, GAME_SHIP_Y - 34};
            g->ammo--;
            happened |= GAME_FIRED;
            break;
        }
    }
    if (bomb && g->bombs > 0 && g->bombing < 0) {
        g->bombs--;
        g->bombing = 0;
        happened |= GAME_BOMBED;
        for (int i = 0; i < GAME_ROCKS; i++) {
            if (g->rocks[i].on && g->rocks[i].y > -10) {
                destroy(g, &g->rocks[i]);
            }
        }
    }
    return happened;
}

static void refill(game_t *g, float dt)
{
    g->next_ammo -= g->ammo < GAME_AMMO ? dt : 0;
    if (g->next_ammo <= 0) {
        g->next_ammo += AMMO_S;
        g->ammo++;
    }
    g->next_bomb -= g->bombs < GAME_BOMBS ? dt : 0;
    if (g->next_bomb <= 0) {
        g->next_bomb += BOMB_S;
        g->bombs++;
    }
}

static unsigned move_shots(game_t *g, float dt)
{
    unsigned happened = 0;
    for (int i = 0; i < GAME_SHOTS; i++) {
        shot_t *shot = &g->shots[i];
        if (!shot->on) {
            continue;
        }
        shot->y -= SHOT_SPEED * dt;
        shot->on = shot->y > -20;
        for (int r = 0; shot->on && r < GAME_ROCKS; r++) {
            rock_t *rock = &g->rocks[r];
            // The way since the last step counts, or a slow picture would let shots jump over small asteroids
            float y = fminf(fmaxf(rock->y, shot->y), shot->y + SHOT_SPEED * dt);
            if (rock->on && touches(shot->x, y, rock->x, rock->y, radii[rock->size] + 6)) {
                shot->on = false;
                destroy(g, rock);
                happened |= GAME_DESTROYED;
            }
        }
    }
    return happened;
}

static unsigned move_rocks(game_t *g, float dt)
{
    unsigned happened = 0;
    for (int i = 0; i < GAME_ROCKS; i++) {
        rock_t *rock = &g->rocks[i];
        if (!rock->on) {
            continue;
        }
        float r = radii[rock->size];
        rock->x += rock->vx * dt;
        rock->y += rock->vy * dt;
        rock->angle += rock->spin * dt;
        if (rock->x < r || rock->x > GAME_SIZE - r) {
            rock->vx = rock->x < r ? fabsf(rock->vx) : -fabsf(rock->vx);
        }
        rock->on = rock->y < GAME_SIZE + r + 10;
        if (!g->over && g->safe <= 0 && touches(g->x, GAME_SHIP_Y, rock->x, rock->y, r * 0.88f + GAME_SHIP_R)) {
            rock->on = false;
            explode(g, rock->x, rock->y, rock->size);
            g->lives--;
            g->safe = SAFE_S;
            g->over = g->lives == 0;
            happened |= g->over ? GAME_OVER : GAME_HIT;
            if (g->over) {
                explode(g, g->x, GAME_SHIP_Y, BLAST_SHIP);
            }
        }
    }
    return happened;
}

unsigned game_step(game_t *g, float steer, bool fire, bool bomb, float dt)
{
    unsigned happened = 0;
    if (!g->over) {
        g->seconds += dt;
        move_ship(g, steer, dt);
        refill(g, dt);
        happened |= use_weapons(g, fire, bomb);
        g->next_rock -= dt;
        if (g->next_rock <= 0) {
            g->next_rock += rock_pause(g) * random_between(g, 0.7f, 1.3f);
            add_rock(g);
        }
    }
    happened |= move_shots(g, dt) | move_rocks(g, dt);
    for (int i = 0; i < GAME_BLASTS; i++) {
        blast_t *blast = &g->blasts[i];
        blast->age += dt;
        blast->on = blast->on && blast->age < (blast->size == BLAST_SHIP ? 2 : 1) * BLAST_S;
    }
    if (g->bombing >= 0) {
        g->bombing += dt;
        g->bombing = g->bombing > BOMB_BLAST_S ? -1 : g->bombing;
    }
    return happened;
}
