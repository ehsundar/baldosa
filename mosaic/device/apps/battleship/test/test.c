// Run with ./dev test battleship. A simple player shows that the game can be played, and that it gets harder.
#include <stdio.h>
#include <stdlib.h>
#include "../main/game.c"

#define CHECK(condition) \
    do { if (!(condition)) { printf("line %d: %s\n", __LINE__, #condition); exit(1); } } while (0)
#define DT 0.025f

typedef enum { WAITS, DODGES, DODGES_AND_SHOOTS } player_t;

// Goes where the most room is among the asteroids that are near
static float steer(const game_t *g)
{
    float best = -1e9f, target = g->x;
    for (float x = 40; x <= 440; x += 10) {
        float room = 200;
        for (int i = 0; i < GAME_ROCKS; i++) {
            const rock_t *rock = &g->rocks[i];
            if (rock->on && rock->y > 60 && rock->y < GAME_SHIP_Y + 50) {
                float when = fmaxf(0, (GAME_SHIP_Y - rock->y) / rock->vy);
                room = fminf(room, fabsf(rock->x + rock->vx * when - x) - radii[rock->size]);
            }
        }
        float value = fminf(room, 70) - 0.05f * fabsf(x - g->x) - 0.02f * fabsf(x - 240);
        if (value > best) {
            best = value;
            target = x;
        }
    }
    return (target - g->x) / 40;
}

static bool aims(const game_t *g)
{
    for (int i = 0; i < GAME_ROCKS; i++) {
        if (g->rocks[i].on && g->rocks[i].y > 40 && g->rocks[i].y < GAME_SHIP_Y && fabsf(g->rocks[i].x - g->x) < radii[g->rocks[i].size]) {
            return true;
        }
    }
    return false;
}

static game_t play(player_t player, uint32_t seed)
{
    game_t g;
    game_start(&g, seed);
    float reload = 0;
    while (!g.over && g.seconds < 600) {
        reload -= DT;
        bool fire = player == DODGES_AND_SHOOTS && reload <= 0 && aims(&g);
        reload = fire ? 0.3f : reload;
        game_step(&g, player == WAITS ? 0 : steer(&g), fire, player == DODGES_AND_SHOOTS && g.lives == 1 && g.safe > 0, DT);
        CHECK(g.x >= 34 && g.x <= GAME_SIZE - 34 && g.ammo >= 0 && g.ammo <= GAME_AMMO && g.bombs >= 0 && g.bombs <= GAME_BOMBS);
    }
    return g;
}

static float average(player_t player, float *share)
{
    enum { GAMES = 200 };
    float seconds = 0;
    *share = 0;
    for (uint32_t seed = 1; seed <= GAMES; seed++) {
        game_t g = play(player, seed * 7919);
        seconds += g.seconds / GAMES;
        *share += g.destroyed / g.seconds / GAMES;
    }
    return seconds;
}

static void test_weapons(void)
{
    game_t g;
    game_start(&g, 1);
    int ammo = g.ammo;
    CHECK(game_step(&g, 0, true, false, DT) == GAME_FIRED && g.ammo == ammo - 1);
    g.ammo = 0;
    CHECK(game_step(&g, 0, true, false, DT) & GAME_EMPTY);

    game_start(&g, 1);
    g.next_rock = 99; // no others
    g.rocks[0] = (rock_t){.on = true, .x = g.x, .y = 100};
    g.rocks[1] = (rock_t){.on = true, .size = 2, .x = 60, .y = 200};
    game_step(&g, 0, true, false, DT);
    unsigned happened = 0;
    for (int i = 0; i < 40; i++) {
        happened |= game_step(&g, 0, false, false, 0.05f); // slow pictures, too
    }
    CHECK((happened & GAME_DESTROYED) && !g.rocks[0].on && g.destroyed == 1);
    CHECK(game_step(&g, 0, false, true, DT) & GAME_BOMBED);
    CHECK(!g.rocks[1].on && g.bombs == 0);
}

static void test_lives(void)
{
    game_t g;
    game_start(&g, 1);
    g.rocks[0] = (rock_t){.on = true, .x = g.x, .y = GAME_SHIP_Y};
    CHECK(game_step(&g, 0, false, false, DT) == GAME_HIT && g.lives == GAME_LIVES - 1);
    g.rocks[0] = (rock_t){.on = true, .x = g.x, .y = GAME_SHIP_Y};
    CHECK(game_step(&g, 0, false, false, DT) == 0); // still safe
    g.safe = 0;
    g.lives = 1;
    CHECK(game_step(&g, 0, false, false, DT) == GAME_OVER && g.over);
    int score = game_score(&g);
    game_step(&g, 1, true, true, DT);
    CHECK(game_score(&g) == score);
}

int main(void)
{
    test_weapons();
    test_lives();
    float share, waiting = average(WAITS, &share), dodging = average(DODGES, &share);
    float shooting = average(DODGES_AND_SHOOTS, &share);
    printf("waiting %.0f s, dodging %.0f s, dodging and shooting %.0f s\n", waiting, dodging, shooting);
    CHECK(waiting < 30 && dodging > 1.5f * waiting && shooting > dodging && shooting < 400);
    // Never enough shots for all of them, not even in the first minute
    game_t g = {.seconds = 0};
    CHECK(1 / AMMO_S < 0.8f / rock_pause(&g));
    float first = rock_speed(&g) / rock_pause(&g);
    g.seconds = 120;
    CHECK(rock_speed(&g) / rock_pause(&g) > 3 * first);
    puts("all tests passed");
}
