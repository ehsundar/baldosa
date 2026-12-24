// Apple-style UI kit for the 480 x 480 AMOLED. See docs/ui.md for the design rules.
//
// Everything here must be called with the LVGL lock held: inside LVGL callbacks and timers,
// or between box_lock() and box_unlock(). Callbacks run in the LVGL task.
#pragma once

#include <stdbool.h>
#include "lvgl.h"
#include "ui_icons.h"

#ifdef __cplusplus
extern "C" {
#endif

// ---- Design tokens ---------------------------------------------------------------------------

// Apple's dark-mode system colours. The greys are the closest ones that stay neutral in RGB565;
// Apple's own (1C1C1E, 2C2C2E) turn greenish on this panel.
#define UI_RED         lv_color_hex(0xFF453A)
#define UI_ORANGE      lv_color_hex(0xFF9F0A)
#define UI_YELLOW      lv_color_hex(0xFFD60A)
#define UI_GREEN       lv_color_hex(0x30D158)
#define UI_TEAL        lv_color_hex(0x40C8E0)
#define UI_BLUE        lv_color_hex(0x0A84FF)
#define UI_INDIGO      lv_color_hex(0x5E5CE6)
#define UI_PINK        lv_color_hex(0xFF375F)
#define UI_BACKGROUND  lv_color_hex(0x000000) // true black: those pixels are off
#define UI_SURFACE     lv_color_hex(0x181818) // cards and list rows
#define UI_SURFACE_2   lv_color_hex(0x282828) // controls
#define UI_SURFACE_3   lv_color_hex(0x484848) // tracks and controls on top of cards
#define UI_TEXT        lv_color_hex(0xFFFFFF)
#define UI_TEXT_2      lv_color_hex(0x98989F) // secondary text

// The panel has about twice the pixel density of Apple's points, so 1 pt = 2 px.
#define UI_GAP_S       8
#define UI_GAP         16
#define UI_CORNER      20   // both screen edges to a round button of 64 px in a corner, as the glass is rounded there
#define UI_MARGIN      24   // screen edge to content, and inside cards
#define UI_TOUCH       88   // smallest comfortable touch target (44 pt)
#define UI_RADIUS      28   // cards
#define UI_ANIM_MS     220

LV_FONT_DECLARE(ui_font_caption)   // 24 px: footnotes, section headers
LV_FONT_DECLARE(ui_font_body)      // 30 px
LV_FONT_DECLARE(ui_font_headline)  // 30 px semibold: buttons, emphasis
LV_FONT_DECLARE(ui_font_title)     // 38 px bold: page titles
LV_FONT_DECLARE(ui_font_number)    // 64 px, only digits, %+,-./: and the units h m s
LV_FONT_DECLARE(ui_font_display)   // 116 px, only digits and -.:
LV_FONT_DECLARE(ui_font_icons_32)
LV_FONT_DECLARE(ui_font_icons_48)

// ---- Basics ----------------------------------------------------------------------------------

// Call once, before anything else here. The system already does it.
void ui_init(lv_display_t *display);

// An empty, non-scrolling black screen.
lv_obj_t *ui_screen(void);

// An invisible container without padding. Give it a layout with lv_obj_set_flex_flow() if needed.
lv_obj_t *ui_box(lv_obj_t *parent);

lv_obj_t *ui_text(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *text);

// `font` is ui_font_icons_32 or ui_font_icons_48.
lv_obj_t *ui_icon(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *icon);

// ---- Navigation ------------------------------------------------------------------------------

// Show the app's first screen. It is deleted when the user leaves the app, so handle its
// LV_EVENT_DELETE to save anything that should still be there next time.
void ui_nav_root(lv_obj_t *screen);

// Slide a screen in; ui_nav_pop() slides back and deletes it.
void ui_nav_push(lv_obj_t *screen);
void ui_nav_pop(void);

// Delete every screen and dialog except the very first screen, and show that. For the system only.
void ui_nav_home(void);

// Create a screen with a title, a back button and swipe-right-to-go-back, and push it. The content
// scrolls under the header, which blurs it.
// Returns its scrolling content column. To clean up, handle LV_EVENT_DELETE on that.
lv_obj_t *ui_page_push(const char *title);

// The same as the first screen, see ui_nav_root(): with a small title in the middle and no way back.
lv_obj_t *ui_page_root(const char *title);

// For the content of either. A page keeps its title there, so do not use its user data.
void ui_page_set_title(lv_obj_t *content, const char *title);

// ---- Controls --------------------------------------------------------------------------------

// Round icon button. Its colours can be changed later with ui_icon_button_set().
lv_obj_t *ui_icon_button(lv_obj_t *parent, const char *icon, int size, lv_event_cb_t on_click, void *user_data);
void ui_icon_button_set(lv_obj_t *button, const char *icon, lv_color_t background, lv_color_t foreground);

// Pill-shaped text button, as wide as its text. Resize it with lv_obj_set_width().
lv_obj_t *ui_button(lv_obj_t *parent, const char *text, lv_color_t background, lv_color_t foreground,
                    lv_event_cb_t on_click, void *user_data);

// Turn a small floating button or bar into frosted glass: it blurs what is behind it. Its background
// colour becomes the tint. Only for elements up to UI_TOUCH high over colourful content, see docs/ui.md.
void ui_glass(lv_obj_t *control);

// Grey out and stop reacting, or back to normal.
void ui_set_enabled(lv_obj_t *control, bool enabled);

typedef void (*ui_value_cb_t)(int value, void *user_data);

// Spinning number wheel. `format` is a printf format for one int, such as "%02d" or "%d min".
lv_obj_t *ui_wheel(lv_obj_t *parent, int min, int max, int step, int value, const char *format,
                   ui_value_cb_t on_change, void *user_data);

// A whole page with one wheel. `on_change` is called as soon as the wheel settles.
void ui_picker_push(const char *title, int min, int max, int step, int value, const char *format,
                    ui_value_cb_t on_change, void *user_data);

// Ask before doing something that cannot be undone. `on_confirm` only runs if the user agrees.
void ui_confirm(const char *title, const char *message, const char *action,
                void (*on_confirm)(void *user_data), void *user_data);

// The same for something that is no loss: `accept` is not red, and `decline` says what happens otherwise.
void ui_offer(const char *title, const char *message, const char *decline, const char *accept,
              void (*on_accept)(void *user_data), void *user_data);

// Tell the user about something that went wrong. Prefer showing it in the page itself.
void ui_alert(const char *title, const char *message);

// ---- Text entry -------------------------------------------------------------------------------

// A page with one line of text and a keyboard. `on_done` gets the text when the blue key is pressed, which needs at least
// `min` characters. The page stays open until ui_nav_pop(), so that something wrong can be corrected.
// Returns an object for the next function, which is deleted with the page.
lv_obj_t *ui_entry_push(const char *title, const char *hint, const char *done, int min, int max,
                        void (*on_done)(const char *text, void *user_data), void *user_data);

// Show `text` instead of what was entered, and ignore the keyboard. NULL goes back to normal.
void ui_entry_set_busy(lv_obj_t *entry, const char *text);

// ---- Lists -----------------------------------------------------------------------------------

// Card that holds rows, as in the iOS Settings app. `header` may be NULL.
lv_obj_t *ui_group(lv_obj_t *parent, const char *header);

// Label on the left, value on the right. With `on_click` it also gets a chevron and is tappable.
lv_obj_t *ui_row(lv_obj_t *group, const char *label, const char *value, lv_event_cb_t on_click, void *user_data);
void ui_row_set_value(lv_obj_t *row, const char *value);

// Empty row for your own content, side by side. It grows with it. `on_click` may be NULL.
lv_obj_t *ui_row_box(lv_obj_t *group, lv_event_cb_t on_click, void *user_data);

// `on_change` gets 0 or 1.
lv_obj_t *ui_row_switch(lv_obj_t *group, const char *label, bool on, ui_value_cb_t on_change, void *user_data);

// `on_change` is called while dragging, `on_release` once at the end. Either may be NULL.
lv_obj_t *ui_row_slider(lv_obj_t *group, const char *icon, int min, int max, int value,
                        ui_value_cb_t on_change, ui_value_cb_t on_release, void *user_data);

// Centred coloured text, for actions. Use UI_BLUE normally and UI_RED for destructive ones.
lv_obj_t *ui_row_action(lv_obj_t *group, const char *label, lv_color_t color, lv_event_cb_t on_click, void *user_data);

// ---- Showing data ----------------------------------------------------------------------------

// Progress ring. `permille` is 0-1000.
lv_obj_t *ui_ring(lv_obj_t *parent, int diameter, int thickness, lv_color_t color);
void ui_ring_set(lv_obj_t *ring, int permille, bool animate);
void ui_ring_set_color(lv_obj_t *ring, lv_color_t color);

// Row of dots, the first `filled` of them coloured.
lv_obj_t *ui_dots(lv_obj_t *parent);
void ui_dots_set(lv_obj_t *dots, int count, int filled, lv_color_t color);

// Small bar chart. The highlighted bar gets the full colour, the others are dimmed.
lv_obj_t *ui_bars(lv_obj_t *parent, int height, int count, const int *values, const char *const *labels,
                  int highlight, lv_color_t color);

#ifdef __cplusplus
}
#endif
