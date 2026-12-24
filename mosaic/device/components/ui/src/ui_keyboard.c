// A keyboard for a screen that is 39 mm wide. A key counts when the finger is lifted, and until then it is shown above the
// finger, so a wrong one can be corrected by sliding.
#include <string.h>
#include "ui.h"

#define KEY_W    46
#define KEY_H    76
#define ROWS     4
#define TOP      (480 - 12 - ROWS * KEY_H) // of the keyboard on the screen
#define SIDE_W   66
#define FIELD_H  56
#define FIELD_Y  (TOP - FIELD_H - 10)
#define PREVIEW  72
#define TEXT_MAX 128
#define KEYS_MAX 14 // in a row

typedef enum { LETTERS, NUMBERS, SYMBOLS } layout_t;
typedef enum { KEY_NONE, KEY_TEXT, KEY_SHIFT, KEY_LAYOUT, KEY_DELETE, KEY_SPACE, KEY_DONE } kind_t;
typedef enum { LOWER, UPPER_ONCE, UPPER } shift_t;

typedef struct {
    kind_t kind;
    char text;       // for KEY_TEXT
    layout_t layout; // for KEY_LAYOUT
    int x, width;
} ui_key_t;

typedef struct {
    lv_obj_t *field, *board, *preview;
    char text[TEXT_MAX], hint[32], done[12];
    int min, max;
    void (*on_done)(const char *text, void *user_data);
    void *user_data;
    layout_t layout;
    shift_t shift;
    int row, column; // of the key under the finger. No row: -1
    bool repeated;   // so lifting the finger does nothing more
    const char *busy;
} entry_t;

static const char *const layouts[][ROWS - 1] = {
    [LETTERS] = {"qwertyuiop", "asdfghjkl", "zxcvbnm"},
    [NUMBERS] = {"1234567890", "-/:;()$&@\"", ".,?!'_"},
    [SYMBOLS] = {"[]{}#%^*+=", "\\|~<>`", ".,?!'_"},
};

// ---- Keys ----

static int get_row(const entry_t *entry, int row, ui_key_t keys[KEYS_MAX])
{
    int count = 0;
    layout_t layout = entry->layout;
    if (row == ROWS - 1) { // clear of the round corners
        keys[count++] = (ui_key_t){KEY_LAYOUT, 0, layout == LETTERS ? NUMBERS : LETTERS, 46, 84};
        keys[count++] = (ui_key_t){KEY_SPACE, ' ', 0, 130, 196};
        keys[count++] = (ui_key_t){KEY_DONE, 0, 0, 326, 108};
        return count;
    }
    const char *texts = layouts[layout][row];
    int letters = strlen(texts), width = row == ROWS - 2 && letters < 7 ? 53 : KEY_W;
    int x = 240 - letters * width / 2;
    if (row == ROWS - 2) {
        keys[count++] = layout == LETTERS ? (ui_key_t){KEY_SHIFT, 0, 0, 10, SIDE_W}
                                          : (ui_key_t){KEY_LAYOUT, 0, layout == NUMBERS ? SYMBOLS : NUMBERS, 10, SIDE_W};
    }
    for (int i = 0; i < letters; i++, x += width) {
        char letter = texts[i];
        if (layout == LETTERS && entry->shift != LOWER) {
            letter += 'A' - 'a';
        }
        keys[count++] = (ui_key_t){KEY_TEXT, letter, 0, x, width};
    }
    if (row == ROWS - 2) {
        keys[count++] = (ui_key_t){KEY_DELETE, 0, 0, 480 - 10 - SIDE_W, SIDE_W};
    }
    return count;
}

static ui_key_t get_key(const entry_t *entry)
{
    ui_key_t keys[KEYS_MAX];
    return entry->row >= 0 && entry->column < get_row(entry, entry->row, keys) ? keys[entry->column] : (ui_key_t){0};
}

static bool may_finish(const entry_t *entry) { return !entry->busy && (int)strlen(entry->text) >= entry->min; }

static void draw_text(lv_layer_t *layer, const lv_font_t *font, lv_color_t color, const char *text, lv_area_t area)
{
    lv_draw_label_dsc_t dsc;
    lv_draw_label_dsc_init(&dsc);
    dsc.font = font;
    dsc.color = color;
    dsc.align = LV_TEXT_ALIGN_CENTER;
    dsc.text = text;
    dsc.text_local = true; // it is gone before the drawing begins
    int height = lv_font_get_line_height(font);
    area.y1 += (lv_area_get_height(&area) - height) / 2;
    area.y2 = area.y1 + height - 1;
    lv_draw_label(layer, &dsc, &area);
}

static void draw_key(const entry_t *entry, lv_layer_t *layer, const ui_key_t *key, int row, bool pressed)
{
    static const char *const names[] = {[LETTERS] = "abc", [NUMBERS] = "123", [SYMBOLS] = "#+="};
    lv_area_t area = {key->x + 3, TOP + row * KEY_H + 4, key->x + key->width - 4, TOP + (row + 1) * KEY_H - 5};
    bool lit = key->kind == KEY_SHIFT && entry->shift != LOWER, done = key->kind == KEY_DONE;
    lv_draw_rect_dsc_t dsc;
    lv_draw_rect_dsc_init(&dsc);
    dsc.radius = 12;
    dsc.bg_color = pressed                                       ? UI_SURFACE_3
                   : done && may_finish(entry)                   ? UI_BLUE
                   : key->kind == KEY_TEXT || key->kind == KEY_SPACE ? UI_SURFACE_2
                                                                 : UI_SURFACE;
    lv_draw_rect(layer, &dsc, &area);
    char letter[2] = {key->text, '\0'};
    lv_color_t color = entry->busy ? UI_SURFACE_3 : UI_TEXT;
    switch (key->kind) {
    case KEY_TEXT: draw_text(layer, &ui_font_body, color, letter, area); break;
    case KEY_SHIFT: draw_text(layer, &ui_font_icons_32, lit ? entry->shift == UPPER ? UI_BLUE : color : UI_TEXT_2, UI_ICON_SHIFT, area); break;
    case KEY_DELETE: draw_text(layer, &ui_font_icons_32, color, UI_ICON_DELETE, area); break;
    case KEY_LAYOUT: draw_text(layer, &ui_font_caption, color, names[key->layout], area); break;
    case KEY_SPACE: draw_text(layer, &ui_font_caption, UI_TEXT_2, "space", area); break;
    case KEY_DONE: draw_text(layer, &ui_font_headline, may_finish(entry) ? UI_TEXT : UI_TEXT_2, entry->done, area); break;
    case KEY_NONE: break;
    }
}

static void on_draw(lv_event_t *event)
{
    const entry_t *entry = lv_event_get_user_data(event);
    for (int row = 0; row < ROWS; row++) {
        ui_key_t keys[KEYS_MAX];
        int count = get_row(entry, row, keys);
        for (int i = 0; i < count; i++) {
            draw_key(entry, lv_event_get_layer(event), &keys[i], row, row == entry->row && i == entry->column);
        }
    }
}

// ---- The text ----

static void show_text(entry_t *entry)
{
    bool hint = entry->busy || entry->text[0] == '\0';
    lv_label_set_text(entry->field, entry->busy ? entry->busy : hint ? entry->hint : entry->text);
    lv_obj_set_style_text_color(entry->field, hint ? UI_TEXT_2 : UI_TEXT, 0);
    // Of a long text, the end is more useful
    lv_point_t size;
    lv_text_get_size(&size, lv_label_get_text(entry->field), &ui_font_body, 0, 0, LV_COORD_MAX, LV_TEXT_FLAG_NONE);
    bool is_long = size.x > lv_obj_get_width(lv_obj_get_parent(entry->field)) - 2 * UI_GAP;
    lv_obj_align(entry->field, is_long ? LV_ALIGN_RIGHT_MID : LV_ALIGN_LEFT_MID, is_long ? -UI_GAP : UI_GAP, 0);
}

static void press(entry_t *entry, ui_key_t key)
{
    size_t length = strlen(entry->text);
    switch (key.kind) {
    case KEY_TEXT:
    case KEY_SPACE:
        if ((int)length < entry->max) {
            entry->text[length] = key.text;
            entry->text[length + 1] = '\0';
        }
        entry->shift = entry->shift == UPPER_ONCE ? LOWER : entry->shift;
        break;
    case KEY_DELETE: entry->text[length ? length - 1 : 0] = '\0'; break;
    case KEY_SHIFT: entry->shift = entry->shift == UPPER ? LOWER : entry->shift + 1; break;
    case KEY_LAYOUT: entry->layout = key.layout; break;
    case KEY_DONE:
        if (may_finish(entry)) {
            entry->on_done(entry->text, entry->user_data);
        }
        return; // the page may be another one now
    case KEY_NONE: return;
    }
    show_text(entry);
    lv_obj_invalidate(entry->board);
}

// ---- The finger ----

// The key that is closest, so there are no gaps to hit
static void find_key(entry_t *entry, lv_point_t point)
{
    ui_key_t keys[KEYS_MAX];
    int row = LV_CLAMP(0, (point.y - TOP) / KEY_H, ROWS - 1), count = get_row(entry, row, keys), best = 0, nearest = 1000;
    for (int i = 0; i < count; i++) {
        int away = LV_ABS(point.x - (keys[i].x + keys[i].width / 2)) - keys[i].width / 2;
        if (away < nearest) {
            nearest = away;
            best = i;
        }
    }
    if (row == entry->row && best == entry->column) {
        return;
    }
    entry->row = row;
    entry->column = best;
    lv_obj_invalidate(entry->board);
    bool shown = keys[best].kind == KEY_TEXT;
    lv_obj_set_hidden(entry->preview, !shown);
    if (shown) {
        char letter[2] = {keys[best].text, '\0'};
        lv_label_set_text(lv_obj_get_child(entry->preview, 0), letter);
        int x = keys[best].x + keys[best].width / 2 - PREVIEW / 2;
        lv_obj_set_pos(entry->preview, LV_CLAMP(4, x, 480 - PREVIEW - 4), TOP + row * KEY_H - PREVIEW - 6);
    }
}

static void let_go(entry_t *entry)
{
    entry->row = -1;
    lv_obj_set_hidden(entry->preview, true);
    lv_obj_invalidate(entry->board);
}

static void on_touch(lv_event_t *event)
{
    entry_t *entry = lv_event_get_user_data(event);
    lv_event_code_t code = lv_event_get_code(event);
    lv_point_t point;
    if (entry->busy) {
        return;
    }
    if (code == LV_EVENT_PRESSED || code == LV_EVENT_PRESSING) {
        lv_indev_get_point(lv_indev_active(), &point);
        entry->repeated = code == LV_EVENT_PRESSED ? false : entry->repeated;
        find_key(entry, point);
    } else if (code == LV_EVENT_LONG_PRESSED_REPEAT) {
        if (get_key(entry).kind == KEY_DELETE) {
            entry->repeated = true;
            press(entry, get_key(entry));
        }
    } else if (code == LV_EVENT_RELEASED) {
        ui_key_t key = get_key(entry);
        let_go(entry);
        if (!entry->repeated) {
            press(entry, key);
        }
    } else if (code == LV_EVENT_PRESS_LOST) {
        let_go(entry);
    }
}

// ---- The page ----

static void on_deleted(lv_event_t *event)
{
    entry_t *entry = lv_event_get_user_data(event);
    lv_memzero(entry, sizeof(*entry)); // it may have been a password
    lv_free(entry);
}

lv_obj_t *ui_entry_push(const char *title, const char *hint, const char *done, int min, int max,
                        void (*on_done)(const char *text, void *user_data), void *user_data)
{
    entry_t *entry = lv_malloc_zeroed(sizeof(*entry));
    LV_ASSERT_MALLOC(entry);
    entry->min = min;
    entry->max = LV_MIN(max, TEXT_MAX - 1);
    entry->on_done = on_done;
    entry->user_data = user_data;
    entry->row = -1;
    strncpy(entry->hint, hint, sizeof(entry->hint) - 1);
    strncpy(entry->done, done, sizeof(entry->done) - 1);

    lv_obj_t *page = ui_page_push(title), *screen = lv_obj_get_screen(page);
    lv_obj_set_scrollable(page, false);
    lv_obj_t *card = ui_box(screen);
    lv_obj_set_size(card, 480 - 2 * UI_CORNER, FIELD_H);
    lv_obj_align(card, LV_ALIGN_TOP_MID, 0, FIELD_Y);
    lv_obj_set_style_bg_color(card, UI_SURFACE, 0);
    lv_obj_set_style_bg_opa(card, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(card, 16, 0);
    lv_obj_update_layout(card);
    entry->field = ui_text(card, &ui_font_body, UI_TEXT, "");

    entry->board = ui_box(screen);
    lv_obj_set_size(entry->board, 480, ROWS * KEY_H);
    lv_obj_align(entry->board, LV_ALIGN_TOP_MID, 0, TOP);
    lv_obj_set_clickable(entry->board, true);
    lv_obj_set_gesture_bubble(entry->board, false); // sliding to the right is not going back
    lv_obj_add_event_cb(entry->board, on_draw, LV_EVENT_DRAW_MAIN, entry);
    static const lv_event_code_t codes[] = {LV_EVENT_PRESSED, LV_EVENT_PRESSING, LV_EVENT_RELEASED, LV_EVENT_PRESS_LOST,
                                            LV_EVENT_LONG_PRESSED_REPEAT};
    for (size_t i = 0; i < sizeof(codes) / sizeof(codes[0]); i++) {
        lv_obj_add_event_cb(entry->board, on_touch, codes[i], entry);
    }

    entry->preview = ui_box(screen);
    lv_obj_set_size(entry->preview, PREVIEW, PREVIEW);
    lv_obj_set_style_radius(entry->preview, 18, 0);
    lv_obj_set_style_bg_color(entry->preview, UI_TEXT, 0);
    lv_obj_set_style_bg_opa(entry->preview, LV_OPA_COVER, 0);
    lv_obj_center(ui_text(entry->preview, &ui_font_title, UI_BACKGROUND, ""));
    lv_obj_set_hidden(entry->preview, true);

    lv_obj_set_user_data(entry->board, entry);
    lv_obj_add_event_cb(screen, on_deleted, LV_EVENT_DELETE, entry);
    show_text(entry);
    return entry->board;
}

void ui_entry_set_busy(lv_obj_t *page, const char *text)
{
    entry_t *entry = lv_obj_get_user_data(page);
    entry->busy = text;
    let_go(entry);
    show_text(entry);
}
