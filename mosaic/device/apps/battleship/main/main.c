// Battleship: a ship that is steered by tilting the device. The menu, the results and the settings are JSON screens in
// app.json; the game is drawn here. The rules are in game.c, the pictures in art.c.
#include <stdlib.h>
#include <string.h>
#include "art.h"
#include "box.h"
#include "field.h"
#include "game.h"

#define FILE_NAME "battleship.bin"
#define FORMAT    1 // of saved_t. Another one is not read
#define TICK_MS   15
#define WORK_MS   12 // of drawing pictures at a time, so that the menu stays usable
#define STEP_MAX  0.05f
#define AFTER_S   1.7f // the last explosion

typedef struct {
    int32_t format;
    int32_t best, games;
    int32_t sensitivity; // 1-5
    int32_t sound;
} saved_t;

static saved_t saved = {FORMAT, 0, 0, 3, true};
static game_t game;
static lv_obj_t *screen, *score_label, *pause_label; // the game's, or NULL in the menu
static lv_timer_t *ticker;
static uint32_t ticked_at, woke_at, frames;
static bool paused, plus_down, minus_down;
static float over_for;
static float straight; // how the device was held when the game began
static bool is_record;

static void save(void) { box_file_save(FILE_NAME, &saved, sizeof(saved)); }

static void play_notes(const char *notes, int ms)
{
    if (saved.sound) {
        box_sound_notes(notes, ms);
    }
}

// ---- The game ----

static void set_paused(bool pause)
{
    paused = pause;
    lv_obj_set_hidden(pause_label, !pause);
}

// Counts the result, also if the user leaves in the middle
static void on_screen_deleted(lv_event_t *event)
{
    int score = game_score(&game);
    is_record = score > saved.best;
    saved.best = LV_MAX(saved.best, score);
    saved.games++;
    save();
    screen = NULL;
    box_screen_lock_turn(false);
    box_screens_refresh();
}

static void end_game(void)
{
    lv_timer_delete(ticker);
    ticker = NULL;
    ui_nav_pop(); // back to the menu, which shows the result
}

// True once for each press
static bool is_pressed(box_key_t key, bool *was_down)
{
    bool down = box_key_is_down(key), pressed = down && !*was_down;
    *was_down = down;
    return pressed;
}

static float get_steer(void)
{
    // At rest 1 g points up, so the side that is lower gets the smaller number
    float tilt = straight - box_motion_read().x, still = 0.02f;
    tilt = tilt > still ? tilt - still : tilt < -still ? tilt + still : 0;
    return tilt * (1.2f + 0.6f * saved.sensitivity);
}

static void tell(unsigned happened)
{
    if (happened & GAME_OVER) {
        play_notes("G4 E4 C4 G3:4", 130);
    } else if (happened & GAME_HIT) {
        play_notes("C5 F#4 C4:2", 70);
    } else if (happened & GAME_BOMBED) {
        play_notes("C6 G5 E5 C5 G4 C4:3", 45);
    } else if (happened & GAME_DESTROYED) {
        play_notes("E4 A3", 45);
    } else if (happened & GAME_FIRED) {
        play_notes("A6 D6", 25);
    }
}

static void on_tick(lv_timer_t *timer)
{
    float dt = LV_MIN(lv_tick_elaps(ticked_at) / 1000.0f, STEP_MAX);
    ticked_at = lv_tick_get();
    bool fire = is_pressed(BOX_KEY_PLUS, &plus_down), bomb = is_pressed(BOX_KEY_MINUS, &minus_down);
    if (!paused && !box_screen_is_on()) {
        set_paused(true);
    }
    if (paused) {
        if (fire) {
            set_paused(false);
        }
        return;
    }
    if (lv_tick_elaps(woke_at) > 5000) { // tilting is not touching, so the screen would dim
        box_screen_wake();
        woke_at = lv_tick_get();
    }
    frames++;
    tell(game_step(&game, get_steer(), fire, bomb, dt));
    field_update(&game, dt);
    static int shown = -1;
    int score = game_score(&game) / 5 * 5;
    if (score != shown) {
        shown = score;
        lv_label_set_text_fmt(score_label, "%d", score);
    }
    over_for += game.over ? dt : 0;
    if (over_for > AFTER_S) {
        end_game();
    }
}

static void on_tap(lv_event_t *event)
{
    if (!game.over) {
        set_paused(!paused);
    }
}

static void start_game(void)
{
    if (screen || !field_is_ready()) {
        return;
    }
    game_start(&game, lv_tick_get());
    paused = is_record = false;
    straight = LV_CLAMP(-0.2f, box_motion_read().x, 0.2f);
    over_for = 0;
    frames = 0;
    plus_down = minus_down = true; // the press that started the game does not shoot
    ticked_at = woke_at = lv_tick_get();

    screen = ui_screen();
    lv_obj_t *field = field_create(screen, &game);
    lv_obj_add_event_cb(field, on_tap, LV_EVENT_CLICKED, NULL);
    score_label = ui_text(screen, &ui_font_title, UI_TEXT, "0");
    lv_obj_align(score_label, LV_ALIGN_TOP_MID, 0, 8);
    pause_label = ui_text(screen, &ui_font_headline, UI_TEXT, "Paused\nTap to go on");
    lv_obj_set_style_text_align(pause_label, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_align(pause_label, LV_ALIGN_CENTER, 0, -20);
    lv_obj_set_hidden(pause_label, true);
    lv_obj_add_event_cb(screen, on_screen_deleted, LV_EVENT_DELETE, NULL);
    box_screen_lock_turn(true);
    ticker = lv_timer_create(on_tick, TICK_MS, NULL);
    ui_nav_push(screen);
}

static void on_event(box_event_t event)
{
    if (screen && !game.over && event == BOX_EVENT_FACE_DOWN) {
        set_paused(true);
    }
}

// ---- The JSON screens ----

static void fill(box_values_t *values)
{
    char time[24];
    int seconds = game.seconds;
    snprintf(time, sizeof(time), "%d:%02d", seconds / 60, seconds % 60);
    box_put_bool(values, "tilts", box_has(BOX_PART_MOTION));
    box_put_bool(values, "ready", field_is_ready());
    box_put_int(values, "prepared", field_prepared());
    box_put_bool(values, "played", !screen && game.seconds > 0);
    box_put_bool(values, "record", is_record);
    box_put_int(values, "score", game_score(&game));
    box_put_int(values, "destroyed", game.destroyed);
    box_put_text(values, "time", time);
    box_put_int(values, "best", saved.best);
    box_put_int(values, "games", saved.games);
    box_put_int(values, "sensitivity", saved.sensitivity);
    box_put_bool(values, "sound", saved.sound);
}

static void on_action(const char *name, const box_values_t *params)
{
    if (strcmp(name, "play") == 0) {
        start_game();
    } else if (strcmp(name, "settings") == 0) {
        saved.sensitivity = LV_CLAMP(1, box_get_int(params, "sensitivity", saved.sensitivity), 5);
        saved.sound = box_get_bool(params, "sound", saved.sound);
        save();
    } else if (strcmp(name, "forget") == 0) {
        saved.best = saved.games = 0;
        save();
    }
}

static void on_prepare(lv_timer_t *timer)
{
    static int shown;
    uint32_t start = lv_tick_get();
    while (!field_is_ready() && lv_tick_elaps(start) < WORK_MS) {
        field_prepare();
    }
    if (field_is_ready()) {
        lv_timer_delete(timer);
    }
    if (field_is_ready() || field_prepared() >= shown + 10) {
        shown = field_prepared();
        box_screens_refresh();
    }
}

static void load(void)
{
    size_t size;
    saved_t *file = box_file_load(FILE_NAME, &size);
    if (file && size == sizeof(saved) && file->format == FORMAT) {
        saved = *file;
    }
    free(file);
}

// ---- For testing: ./dev send "game" ----

static void on_game(const char *args)
{
    printf("%.1f s, %u frames (%.0f per second), score %d, lives %d, ammo %d, bombs %d, ship at %.0f%s\n", game.seconds,
           (unsigned)frames, frames / LV_MAX(game.seconds, 0.1f), game_score(&game), game.lives, game.ammo, game.bombs, game.x,
           paused ? ", paused" : "");
}

void app_main(void)
{
    static const box_screens_t screens = {fill, on_action};
    load();
    box_close_set(field_free);
    box_event_set(on_event);
    box_console_add("game", on_game);
    lv_timer_create(on_prepare, 5, NULL);
    box_screens_open(&screens);
}
