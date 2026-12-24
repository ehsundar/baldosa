// Run with ./dev test pomodoro
#include <stdio.h>
#include <stdlib.h>
#include "../main/history.c"
#include "../main/pomodoro.c"

#define CHECK(condition) \
    do { if (!(condition)) { printf("line %d: %s\n", __LINE__, #condition); exit(1); } } while (0)
#define MIN 60000LL

static const pomo_config_t config = {.minutes = {25, 5, 15}, .cycle = 2, .auto_break = true};

static void test_pause_keeps_remaining_time(void)
{
    pomo_t pomo;
    pomo_init(&pomo, &config);
    CHECK(pomo.status == POMO_READY && pomo_remaining_ms(&pomo, 0) == 25 * MIN);
    pomo_toggle(&pomo, 1000);
    CHECK(pomo_remaining_ms(&pomo, 1000 + 10 * MIN) == 15 * MIN);
    pomo_toggle(&pomo, 1000 + 10 * MIN);
    CHECK(pomo.status == POMO_PAUSED && !pomo_tick(&pomo, 100 * MIN));
    CHECK(pomo_remaining_ms(&pomo, 100 * MIN) == 15 * MIN);
    pomo_toggle(&pomo, 100 * MIN);
    CHECK(!pomo_tick(&pomo, 115 * MIN - 1));
    CHECK(pomo_tick(&pomo, 115 * MIN));
}

static void test_goes_on_while_closed(void)
{
    pomo_t pomo;
    pomo_config_t both = config;
    both.auto_focus = true;
    pomo_init(&pomo, &both);
    pomo_toggle(&pomo, 0);
    pomo_check(&pomo, 61 * MIN);
    int64_t ends[4];
    int ended = 0;
    for (int64_t end = pomo.end_ms; pomo_tick(&pomo, 61 * MIN); end = pomo.end_ms) {
        CHECK(ended < 4);
        ends[ended++] = end;
    }
    CHECK(ended == 3 && ends[0] == 25 * MIN && ends[1] == 30 * MIN && ends[2] == 55 * MIN);
    CHECK(pomo.phase == POMO_LONG_BREAK && pomo.completed == 2 && pomo_remaining_ms(&pomo, 61 * MIN) == 9 * MIN);

    // Forgotten for days: what ran is finished, and nothing else begins
    CHECK(pomo_tick(&pomo, 5000 * MIN) && !pomo_tick(&pomo, 5000 * MIN));
    CHECK(pomo.phase == POMO_FOCUS && pomo.status == POMO_READY);
}

static void test_clock_and_damage(void)
{
    pomo_t pomo;
    pomo_init(&pomo, &config);
    pomo_toggle(&pomo, 1000 * MIN);
    pomo_check(&pomo, 1010 * MIN);
    CHECK(pomo.status == POMO_RUNNING);
    pomo_check(&pomo, 10 * MIN); // the clock was lost
    CHECK(pomo.status == POMO_PAUSED && pomo_remaining_ms(&pomo, 10 * MIN) == 25 * MIN);
    pomo.phase = 9;
    pomo_check(&pomo, 0);
    CHECK(pomo.phase == POMO_FOCUS && pomo.status == POMO_READY && pomo.completed == 0);
}

static void test_full_cycle(void)
{
    pomo_t pomo;
    pomo_init(&pomo, &config);
    pomo_toggle(&pomo, 0);
    CHECK(pomo_tick(&pomo, 25 * MIN));
    CHECK(pomo.phase == POMO_SHORT_BREAK && pomo.status == POMO_RUNNING && pomo.completed == 1);
    CHECK(pomo_tick(&pomo, 30 * MIN));
    CHECK(pomo.phase == POMO_FOCUS && pomo.status == POMO_READY); // auto_focus is off
    pomo_toggle(&pomo, 40 * MIN);
    CHECK(pomo_tick(&pomo, 65 * MIN));
    CHECK(pomo.phase == POMO_LONG_BREAK && pomo.completed == 2);
    CHECK(pomo_tick(&pomo, 80 * MIN));
    CHECK(pomo.phase == POMO_FOCUS && pomo.completed == 0);
}

static void test_skip_and_reset(void)
{
    pomo_t pomo;
    pomo_init(&pomo, &config);
    pomo_toggle(&pomo, 0);
    pomo_skip(&pomo, MIN);
    CHECK(pomo.phase == POMO_SHORT_BREAK && pomo.completed == 0);
    pomo_reset(&pomo);
    CHECK(pomo.status == POMO_READY && pomo.remaining_ms == 5 * MIN);
    pomo_skip(&pomo, 2 * MIN);
    CHECK(pomo.phase == POMO_FOCUS && pomo.status == POMO_READY);
}

static void test_config_change(void)
{
    pomo_t pomo;
    pomo_init(&pomo, &config);
    pomo.config.minutes[POMO_FOCUS] = 50;
    pomo_config_changed(&pomo);
    CHECK(pomo.remaining_ms == 50 * MIN);
    pomo_toggle(&pomo, 0);
    pomo.config.minutes[POMO_FOCUS] = 10;
    pomo_config_changed(&pomo);
    CHECK(pomo_remaining_ms(&pomo, 20 * MIN) == 30 * MIN);
    pomo_restart_cycle(&pomo);
    CHECK(pomo.status == POMO_READY && pomo.remaining_ms == 10 * MIN);
}

static void test_history(void)
{
    history_t history = {0};
    history_add(&history, 20000, 1500, 1);
    history_add(&history, 20000, 60, 0);
    CHECK(history_get(&history, 20000).seconds == 1560 && history_get(&history, 20000).sessions == 1);
    CHECK(history_get(&history, 20001).seconds == 0);
    history_add(&history, 20007, 10, 1);
    CHECK(history_get(&history, 20007).seconds == 10 && history_get(&history, 20000).seconds == 0);
}

int main(void)
{
    test_pause_keeps_remaining_time();
    test_goes_on_while_closed();
    test_clock_and_damage();
    test_full_cycle();
    test_skip_and_reset();
    test_config_change();
    test_history();
    puts("all tests passed");
}
