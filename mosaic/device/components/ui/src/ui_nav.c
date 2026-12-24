#include "ui.h"
#include "ui_blur.h"

#define MAX_DEPTH 12
#define HEADER    (UI_CORNER + 64 + UI_GAP_S)

static lv_obj_t *stack[MAX_DEPTH];
static int depth;
static int root; // position of the running app's first screen, or 0 for the home screen

void ui_nav_root(lv_obj_t *screen)
{
    LV_ASSERT_MSG(depth < MAX_DEPTH, "too many pages");
    root = depth;
    stack[depth++] = screen;
    lv_screen_load(screen);
}

void ui_nav_home(void)
{
    // LVGL ignores a request to load the active screen, even while another one is sliding in. Going
    // through an empty screen ends any such animation, so that everything can be deleted safely.
    lv_obj_t *blank = ui_screen();
    lv_screen_load(blank);
    lv_screen_load(stack[0]);
    lv_obj_delete(blank);
    while (depth > 1) {
        lv_obj_delete(stack[--depth]);
    }
    root = 0;
    lv_obj_clean(lv_layer_top()); // dialogs
}

void ui_nav_push(lv_obj_t *screen)
{
    LV_ASSERT_MSG(depth > 0 && depth < MAX_DEPTH, "no root screen, or too many pages");
    stack[depth++] = screen;
    lv_screen_load_anim(screen, LV_SCREEN_LOAD_ANIM_OVER_LEFT, UI_ANIM_MS, 0, false);
}

void ui_nav_pop(void)
{
    if (depth > root + 1) {
        depth--;
        lv_screen_load_anim(stack[depth - 1], LV_SCREEN_LOAD_ANIM_OUT_RIGHT, UI_ANIM_MS, 0, true);
    }
}

static void on_back(lv_event_t *event)
{
    ui_nav_pop();
}

static void on_gesture(lv_event_t *event)
{
    lv_indev_t *indev = lv_indev_active();
    if (lv_indev_get_gesture_dir(indev) == LV_DIR_RIGHT) {
        lv_indev_wait_release(indev); // otherwise lifting the finger would also press a button
        ui_nav_pop();
    }
}

// Returns the content, whose user data is the label of the title
static lv_obj_t *create_page(const char *title, bool can_go_back)
{
    lv_obj_t *screen = ui_screen();
    if (can_go_back) {
        lv_obj_add_event_cb(screen, on_gesture, LV_EVENT_GESTURE, NULL);
    }

    lv_obj_t *content = ui_box(screen);
    lv_obj_set_size(content, lv_pct(100), lv_pct(100));
    lv_obj_set_flex_flow(content, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_hor(content, UI_MARGIN, 0);
    lv_obj_set_style_pad_top(content, HEADER + UI_GAP_S, 0);
    lv_obj_set_style_pad_bottom(content, 2 * UI_MARGIN, 0); // lifts the last row out of the rounded corners
    lv_obj_set_style_pad_row(content, UI_MARGIN, 0);
    lv_obj_set_scrollable(content, true);
    lv_obj_set_clickable(content, true);
    lv_obj_set_scroll_dir(content, LV_DIR_VER);
    lv_obj_set_scrollbar_mode(content, LV_SCROLLBAR_MODE_ACTIVE);
    lv_obj_set_style_width(content, 6, LV_PART_SCROLLBAR);
    lv_obj_set_style_radius(content, 3, LV_PART_SCROLLBAR);
    lv_obj_set_style_pad_right(content, 6, LV_PART_SCROLLBAR);
    lv_obj_set_style_pad_top(content, HEADER, LV_PART_SCROLLBAR);
    lv_obj_set_style_bg_color(content, UI_TEXT_2, LV_PART_SCROLLBAR);
    lv_obj_set_style_bg_opa(content, LV_OPA_COVER, LV_PART_SCROLLBAR);

    // The header floats above the content, which scrolls underneath it
    lv_obj_t *bar = ui_box(screen);
    lv_obj_set_size(bar, lv_pct(100), HEADER);
    lv_obj_set_clickable(bar, true); // otherwise touches would reach the rows underneath
    lv_obj_set_style_bg_color(bar, UI_BACKGROUND, 0);
    lv_obj_set_style_bg_grad_color(bar, UI_BACKGROUND, 0);
    lv_obj_set_style_bg_grad_dir(bar, LV_GRAD_DIR_VER, 0);
    lv_obj_set_style_bg_opa(bar, LV_OPA_COVER, 0);
    lv_obj_set_style_bg_main_opa(bar, LV_OPA_90, 0);
    lv_obj_set_style_bg_grad_opa(bar, LV_OPA_50, 0);
    ui_blur_behind(bar, content);
    lv_obj_t *label = ui_text(bar, can_go_back ? &ui_font_title : &ui_font_headline, UI_TEXT, title);
    if (can_go_back) {
        lv_obj_t *back = ui_icon_button(bar, UI_ICON_BACK, 64, on_back, NULL);
        lv_obj_align(back, LV_ALIGN_TOP_LEFT, UI_CORNER, UI_CORNER);
        lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_DOTS);
        lv_obj_set_size(label, 480 - 100 - UI_MARGIN, lv_font_get_line_height(&ui_font_title));
        lv_obj_align_to(label, back, LV_ALIGN_OUT_RIGHT_MID, UI_GAP, 0);
    } else {
        lv_obj_align(label, LV_ALIGN_TOP_MID, 0, 18);
    }
    lv_obj_set_user_data(content, label);
    return content;
}

lv_obj_t *ui_page_push(const char *title)
{
    lv_obj_t *content = create_page(title, true);
    ui_nav_push(lv_obj_get_screen(content));
    return content;
}

lv_obj_t *ui_page_root(const char *title)
{
    lv_obj_t *content = create_page(title, false);
    ui_nav_root(lv_obj_get_screen(content));
    return content;
}

void ui_page_set_title(lv_obj_t *content, const char *title)
{
    lv_label_set_text(lv_obj_get_user_data(content), title);
}
