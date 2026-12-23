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

static void test_save_and_restore(void)
{
    pomo_t pomo, restored;
    pomo_init(&pomo, &config);
    pomo_toggle(&pomo, 0);
    pomo_tick(&pomo, 25 * MIN); // now in the short break
    pomo_saved_t saved = pomo_save(&pomo, 27 * MIN);
    pomo_init(&restored, &config);
    pomo_restore(&restored, &saved);
    CHECK(restored.phase == POMO_SHORT_BREAK && restored.status == POMO_PAUSED && restored.completed == 1);
    CHECK(pomo_remaining_ms(&restored, 500 * MIN) == 3 * MIN && restored.total_ms == 5 * MIN);

    pomo_init(&pomo, &config);
    saved = pomo_save(&pomo, 0);
    pomo_restore(&restored, &saved);
    CHECK(restored.phase == POMO_FOCUS && restored.status == POMO_READY && restored.completed == 0);

    saved.phase = 9;
    pomo_restore(&restored, &saved);
    CHECK(restored.phase == POMO_FOCUS);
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
    test_save_and_restore();
    test_full_cycle();
    test_skip_and_reset();
    test_config_change();
    test_history();
    puts("all tests passed");
}
