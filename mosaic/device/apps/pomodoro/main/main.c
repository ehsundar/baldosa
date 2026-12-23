// Pomodoro timer. This file holds the timer screen and connects the rules in pomodoro.c to it.
#include <stdio.h>
#include <stdlib.h>
#include "app.h"
#include "box.h"
#include "esp_log.h"
#include "esp_timer.h"

static const char *TAG = "pomodoro";

pomo_t pomo;
history_t history;

static lv_obj_t *ring, *phase_label, *time_label, *dots, *play_button, *reset_button;

static int64_t now_ms(void)
{
    return esp_timer_get_time() / 1000;
}

// ---- Saved state ----

static void load(void)
{
    const pomo_config_t config = {
        .minutes = {box_store_get_int("focus", 25), box_store_get_int("short", 5), box_store_get_int("long", 15)},
        .cycle = box_store_get_int("cycle", 4),
        .auto_break = box_store_get_int("auto_break", true),
        .auto_focus = box_store_get_int("auto_focus", false),
    };
    pomo_init(&pomo, &config);
    box_store_get_blob("history", &history, sizeof(history));

    pomo_saved_t saved;
    if (box_store_get_blob("timer", &saved, sizeof(saved))) {
        pomo_restore(&pomo, &saved);
    }
}

// Apps stop when the user leaves them, so the timer waits, paused, for the next time.
static void on_leave(lv_event_t *event)
{
    pomo_saved_t saved = pomo_save(&pomo, now_ms());
    box_store_set_blob("timer", &saved, sizeof(saved));
}

static void record_focus(int64_t milliseconds, int sessions)
{
    history_add(&history, box_clock_day(), milliseconds / 1000, sessions);
    if (box_clock_is_set()) { // without a date it only counts until the next restart
        box_store_set_blob("history", &history, sizeof(history));
    }
}

// ---- Timer screen ----

static lv_color_t phase_color(void)
{
    return pomo.phase == POMO_FOCUS ? FOCUS_COLOR
           : pomo.phase == POMO_SHORT_BREAK ? SHORT_BREAK_COLOR : LONG_BREAK_COLOR;
}

static void show_time(bool animate)
{
    static int shown = -1;
    int64_t remaining = pomo_remaining_ms(&pomo, now_ms());
    int seconds = (remaining + 999) / 1000;
    if (seconds != shown) {
        shown = seconds;
        lv_label_set_text_fmt(time_label, "%02d:%02d", seconds / 60, seconds % 60);
    }
    ui_ring_set(ring, remaining * 1000 / pomo.total_ms, animate);
}

// Call after anything but the time has changed.
static void show_all(void)
{
    static const char *const names[] = {"Focus", "Short break", "Long break"};
    bool paused = pomo.status == POMO_PAUSED;
    bool running = pomo.status == POMO_RUNNING;
    lv_color_t color = phase_color();

    lv_label_set_text(phase_label, paused ? "Paused" : names[pomo.phase]);
    lv_obj_set_style_text_color(phase_label, paused ? UI_TEXT_2 : color, 0);
    lv_obj_set_style_text_color(time_label, paused ? UI_TEXT_2 : UI_TEXT, 0);
    ui_ring_set_color(ring, color);
    ui_dots_set(dots, pomo.config.cycle, pomo.completed, FOCUS_COLOR);
    ui_icon_button_set(play_button, running ? UI_ICON_PAUSE : UI_ICON_PLAY, running ? UI_SURFACE_2 : color,
                       running ? UI_TEXT : UI_BACKGROUND);
    ui_set_enabled(reset_button, pomo.status != POMO_READY);
    box_screen_keep_on(running);
    show_time(true);
}

static void toggle(void)
{
    pomo_toggle(&pomo, now_ms());
    show_all();
}

static void skip(void)
{
    if (pomo.phase == POMO_FOCUS && pomo.status != POMO_READY) {
        record_focus(pomo.total_ms - pomo_remaining_ms(&pomo, now_ms()), 0);
    }
    pomo_skip(&pomo, now_ms());
    show_all();
}

static void on_toggle(lv_event_t *event) { toggle(); }
static void on_skip(lv_event_t *event) { skip(); }
static void on_settings(lv_event_t *event) { settings_page_open(); }
static void on_stats(lv_event_t *event) { stats_page_open(); }

static void on_reset(lv_event_t *event)
{
    pomo_reset(&pomo);
    show_all();
}

static void on_tick(lv_timer_t *timer)
{
    pomo_phase_t phase = pomo.phase;
    int64_t length = pomo.total_ms;
    if (pomo_tick(&pomo, now_ms())) {
        ESP_LOGI(TAG, "phase %d finished, %d in this cycle", phase, pomo.completed);
        if (phase == POMO_FOCUS) {
            record_focus(length, 1);
        }
        box_sound_play(phase == POMO_FOCUS ? BOX_SOUND_DOWN : BOX_SOUND_UP);
        box_screen_wake();
        show_all();
    } else {
        show_time(false);
    }
}

static lv_obj_t *create_timer_screen(void)
{
    lv_obj_t *screen = ui_screen();
    lv_obj_add_event_cb(screen, on_leave, LV_EVENT_DELETE, NULL);
    ring = ui_ring(screen, 480 - 2 * UI_EDGE, 24, FOCUS_COLOR);
    lv_obj_center(ring);

    // The whole middle starts and pauses, so there is no need to aim.
    lv_obj_t *middle = ui_box(screen);
    lv_obj_set_size(middle, 300, 340);
    lv_obj_center(middle);
    lv_obj_set_clickable(middle, true);
    lv_obj_add_event_cb(middle, on_toggle, LV_EVENT_CLICKED, NULL);

    phase_label = ui_text(middle, &ui_font_headline, FOCUS_COLOR, "");
    lv_obj_align(phase_label, LV_ALIGN_TOP_MID, 0, 26);
    time_label = ui_text(screen, &ui_font_display, UI_TEXT, "");
    lv_obj_align(time_label, LV_ALIGN_CENTER, 0, -38);
    dots = ui_dots(middle);
    lv_obj_align(dots, LV_ALIGN_TOP_MID, 0, 198);
    play_button = ui_icon_button(middle, UI_ICON_PLAY, 96, on_toggle, NULL);
    lv_obj_align(play_button, LV_ALIGN_BOTTOM_MID, 0, 0);

    // The ring leaves the four corners free.
    const int size = 72, inset = 2; // just clear of the ring
    lv_obj_align(ui_icon_button(screen, UI_ICON_SETTINGS, size, on_settings, NULL), LV_ALIGN_TOP_LEFT, inset, inset);
    lv_obj_align(ui_icon_button(screen, UI_ICON_CHART, size, on_stats, NULL), LV_ALIGN_TOP_RIGHT, -inset, inset);
    reset_button = ui_icon_button(screen, UI_ICON_RESTART, size, on_reset, NULL);
    lv_obj_align(reset_button, LV_ALIGN_BOTTOM_LEFT, inset, -inset);
    lv_obj_align(ui_icon_button(screen, UI_ICON_SKIP, size, on_skip, NULL), LV_ALIGN_BOTTOM_RIGHT, -inset, -inset);
    return screen;
}

// ---- Used by the other pages ----

void app_config_changed(void)
{
    box_store_set_int("focus", pomo.config.minutes[POMO_FOCUS]);
    box_store_set_int("short", pomo.config.minutes[POMO_SHORT_BREAK]);
    box_store_set_int("long", pomo.config.minutes[POMO_LONG_BREAK]);
    box_store_set_int("cycle", pomo.config.cycle);
    box_store_set_int("auto_break", pomo.config.auto_break);
    box_store_set_int("auto_focus", pomo.config.auto_focus);
    pomo_config_changed(&pomo);
    show_all();
}

void app_restart_cycle(void)
{
    pomo_restart_cycle(&pomo);
    show_all();
}

// ---- Console commands for testing: ./dev send "ff 1490" state ----

static void on_fast_forward(const char *args)
{
    pomo.end_ms -= atoi(args) * 1000LL;
}

static void on_state(const char *args)
{
    history_day_t today = history_get(&history, box_clock_day());
    printf("phase %d, status %d, completed %d/%d, remaining %d s, today %d s in %d sessions\n", pomo.phase,
           pomo.status, pomo.completed, pomo.config.cycle, (int)(pomo_remaining_ms(&pomo, now_ms()) / 1000),
           (int)today.seconds, (int)today.sessions);
}

void app_main(void)
{
    load();
    ui_nav_root(create_timer_screen());
    show_all();
    lv_timer_create(on_tick, 100, NULL);
    box_key_set(toggle, skip);
    box_console_add("ff", on_fast_forward);
    box_console_add("state", on_state);
}
