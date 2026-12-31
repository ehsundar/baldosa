// BUI documents are trees of JSON objects with a `type`. Reading is tolerant, as BUI §9 demands: unknown
// fields are ignored, unknown values fall back to the default, unknown components to their `fallback`.
#include "bui.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>
#include "bui_format.h"
#include "esp_log.h"
#include "ui.h"

#define MAX_DEPTH  12
#define UPDATE     "Update the device to see this."
#define SIDE       160 // narrowest column next to something else, before it moves to a line of its own

LV_FONT_DECLARE(bui_font_icons)
LV_FONT_DECLARE(ui_font_persian)

static const char *TAG = "bui";

#define COLUMN     144 // of a grid: three fit between the margins
#define TILE       104 // a picture in a grid
#define PICTURE    124
#define THUMBNAIL  72  // in a row
#define TRAILING   220 // widest text at the end of a row

#define RING       264 // leaves room for a button below it
#define LIVE       4   // components of one page that follow values
#define METER      21  // columns, like the web
#define METER_HIGH 88
#define METER_LOW  8
#define READ_EVERY 4   // words change less often than a sound
#define AT_END     80  // so close to the end counts as being there
#define INPUTS     32  // that buttons can reach on one page

typedef struct binding binding_t;

typedef struct {
    binding_t *binding;
    lv_obj_t *group; // the card it is on
} input_t;

// A component with `$live` in it
typedef struct {
    const cJSON *node;
    lv_obj_t *object;
    char *shown; // transcript: its lines as text
} live_t;

typedef struct bui_view {
    cJSON *document;
    cJSON *forms; // {form id: {input name: value}}
    lv_obj_t *content;
    bui_host_t host;
    bool edited;
    input_t inputs[INPUTS];
    int input_count;
    live_t live[LIVE];
    int live_count;
    unsigned beats; // of bui_view_follow()
    bool behind;    // the end is further down, and the page is still on its way
    char selected[48]; // name of an input, or empty
} page_t;

// Where something is being drawn
typedef struct {
    page_t *page;
    const cJSON *form; // around it, or NULL
    int depth;
    bool in_grid;
} place_t;

// What a control belongs to
struct binding {
    page_t *page;
    const cJSON *node, *form;
    lv_obj_t *label; // stepper: shows the value
};

static void draw_children(place_t place, lv_obj_t *parent, const cJSON *children, bool side_by_side);
static void draw(place_t place, lv_obj_t *parent, const cJSON *node, bool side_by_side);

// ---- Reading JSON ----

static const cJSON *get(const cJSON *node, const char *key)
{
    return cJSON_GetObjectItemCaseSensitive(node, key);
}

// Never NULL
static const char *text_of(const cJSON *node, const char *key)
{
    const char *text = cJSON_GetStringValue(get(node, key));
    return text ? text : "";
}

static bool is(const cJSON *node, const char *key, const char *value)
{
    return strcmp(text_of(node, key), value) == 0;
}

static bool flag(const cJSON *node, const char *key)
{
    return cJSON_IsTrue(get(node, key));
}

static double number_of(const cJSON *node, const char *key, double otherwise)
{
    const cJSON *item = get(node, key);
    return cJSON_IsNumber(item) ? item->valuedouble : otherwise;
}

static bool is_any(const char *text, const char *const *list)
{
    for (; *list; list++) {
        if (strcmp(text, *list) == 0) {
            return true;
        }
    }
    return false;
}

static int utc_offset;

void bui_set_utc_offset(int seconds) { utc_offset = seconds; }

static bool is_live(const cJSON *node, const char *key) { return cJSON_HasObjectItem(get(node, key), "$live"); }

// The value of a prop, also of one that is `$live`
static const cJSON *value_of(const page_t *page, const cJSON *node, const char *key)
{
    if (!is_live(node, key)) {
        return get(node, key);
    }
    return page->host.live ? page->host.live(text_of(get(node, key), "$live"), page->host.user_data) : NULL;
}

// ---- Tokens ----

static lv_color_t tone_of(const cJSON *node, lv_color_t otherwise)
{
    const char *tone = text_of(node, "tone");
    return strcmp(tone, "secondary") == 0 ? UI_TEXT_2
         : strcmp(tone, "positive") == 0  ? UI_GREEN
         : strcmp(tone, "warning") == 0   ? UI_ORANGE
         : strcmp(tone, "danger") == 0    ? UI_RED
         : strcmp(tone, "info") == 0      ? UI_BLUE
                                          : otherwise;
}

static const lv_font_t *font_of(const cJSON *node)
{
    const char *style = text_of(node, "style");
    return strcmp(style, "title") == 0      ? &ui_font_title
           : strcmp(style, "headline") == 0 ? &ui_font_headline
           : strcmp(style, "caption") == 0  ? &ui_font_caption
                                            : &ui_font_body;
}

static int spacing_of(const cJSON *node)
{
    static const struct {
        const char *name;
        int pixels;
    } sizes[] = {{"none", 0}, {"xs", 4}, {"s", UI_GAP_S}, {"l", UI_MARGIN}, {"xl", 2 * UI_GAP}};
    for (int i = 0; i < sizeof(sizes) / sizeof(sizes[0]); i++) {
        if (is(node, "spacing", sizes[i].name)) {
            return sizes[i].pixels;
        }
    }
    return UI_GAP;
}

// NULL if this device has no such icon
static const char *icon_of(const char *name)
{
    static const struct {
        const char *name, *text;
    } icons[] = {
#include "bui_icons.inc"
    };
    for (int i = 0; i < sizeof(icons) / sizeof(icons[0]); i++) {
        if (strcmp(name, icons[i].name) == 0) {
            return icons[i].text;
        }
    }
    return NULL;
}

// ---- Actions ----

static void run(page_t *page, const cJSON *action, const cJSON *form)
{
    static const char *const known[] = {"navigate", "submit",     "call",    "open_url", "share", "copy",
                                        "refresh",  "grid_focus", "sign_in", "sign_out", NULL};
    if (is(action, "type", "dismiss")) {
        ui_nav_pop();
    } else if (is(action, "type", "submit")) {
        const char *id = text_of(action, "form");
        page->host.on_action(action, get(page->forms, id[0] ? id : text_of(form, "id")), page->host.user_data);
    } else if (is_any(text_of(action, "type"), known)) {
        page->host.on_action(action, NULL, page->host.user_data);
    } else if (get(action, "fallback")) {
        run(page, get(action, "fallback"), form);
    } else {
        ui_alert("Not available here", UPDATE);
    }
}

// The user changed an input. A form whose own `submit` is for the system acts at once, as settings do. One that
// belongs to a server waits for its button.
static void on_edited(const binding_t *binding)
{
    const cJSON *submit = get(binding->form, "submit");
    const char *id = text_of(submit, "action_id");
    if (strncmp(id, "system.", 7) == 0 || strncmp(id, "app.", 4) == 0) {
        run(binding->page, submit, binding->form);
    } else {
        binding->page->edited = true;
    }
}

static void on_unbind(lv_event_t *event)
{
    free(lv_event_get_user_data(event));
}

// Freed together with `object`, which is the control or something around it
static binding_t *bind(place_t place, lv_obj_t *object, const cJSON *node)
{
    binding_t *binding = malloc(sizeof(*binding));
    LV_ASSERT_MALLOC(binding);
    *binding = (binding_t){.page = place.page, .node = node, .form = place.form};
    lv_obj_add_event_cb(object, on_unbind, LV_EVENT_DELETE, binding);
    return binding;
}

static void on_confirmed(void *user_data)
{
    const binding_t *binding = user_data;
    run(binding->page, get(binding->node, "action"), binding->form);
}

static void on_tap(lv_event_t *event)
{
    binding_t *binding = lv_event_get_user_data(event);
    const cJSON *confirm = get(binding->node, "confirm");
    if (confirm) {
        const char *label = text_of(confirm, "confirm_label");
        ui_confirm(text_of(confirm, "title"), text_of(confirm, "message"), label[0] ? label : "OK", on_confirmed,
                   binding);
    } else {
        on_confirmed(binding);
    }
}

// Runs the `action` of `node` on a tap, if it has one
static void make_tappable(place_t place, lv_obj_t *object, const cJSON *node)
{
    if (get(node, "action")) {
        lv_obj_set_clickable(object, true);
        lv_obj_add_event_cb(object, on_tap, LV_EVENT_CLICKED, bind(place, object, node));
    }
    ui_set_enabled(object, !flag(node, "disabled"));
}

// ---- Pieces ----

static lv_obj_t *column(lv_obj_t *parent, int gap)
{
    lv_obj_t *box = ui_box(parent);
    lv_obj_set_width(box, lv_pct(100));
    lv_obj_set_flex_flow(box, LV_FLEX_FLOW_COLUMN);
    lv_obj_set_style_pad_row(box, gap, 0);
    return box;
}

// Children move to the next line when there is no room
static lv_obj_t *line(lv_obj_t *parent, int gap)
{
    lv_obj_t *box = ui_box(parent);
    lv_obj_set_width(box, lv_pct(100));
    lv_obj_set_flex_flow(box, LV_FLEX_FLOW_ROW_WRAP);
    lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_START);
    lv_obj_set_style_pad_column(box, gap, 0);
    lv_obj_set_style_pad_row(box, UI_GAP_S, 0);
    return box;
}

static lv_obj_t *card(lv_obj_t *parent)
{
    lv_obj_t *box = column(parent, UI_GAP_S);
    lv_obj_set_style_bg_color(box, UI_SURFACE, 0);
    lv_obj_set_style_bg_opa(box, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(box, UI_RADIUS, 0);
    lv_obj_set_style_pad_all(box, UI_MARGIN, 0);
    return box;
}

// Persian letters reach further down than Latin ones, so a line with them is as high as their font says, and Latin words
// in it come from the other one. A little room at the side, because the first letter reaches out of it.
static void suit_script(lv_obj_t *label, const char *text)
{
    static lv_font_t persian, latin;
    if (persian.dsc == NULL) { // copies, because the one falls back to the other as well
        latin = ui_font_body;
        latin.fallback = NULL;
        persian = ui_font_persian;
        persian.fallback = &latin;
    }
    bool rtl = bui_format_is_rtl(text);
    const lv_font_t *font = lv_obj_get_style_text_font(label, 0);
    if (rtl && font == &ui_font_body) {
        lv_obj_set_style_text_font(label, &persian, 0);
    } else if (!rtl && font == &persian) {
        lv_obj_set_style_text_font(label, &ui_font_body, 0);
    }
    lv_obj_set_style_pad_hor(label, rtl ? 6 : 0, 0);
}

// Text that breaks into lines
static lv_obj_t *paragraph(lv_obj_t *parent, const lv_font_t *font, lv_color_t color, const char *text,
                           bool side_by_side)
{
    char *shown = bui_format_rtl(text);
    lv_obj_t *label = ui_text(parent, font, color, shown ? shown : text);
    free(shown);
    suit_script(label, text);
    if (side_by_side) {
        lv_obj_set_style_max_width(label, 480 - 4 * UI_MARGIN, 0);
    } else {
        lv_obj_set_width(label, lv_pct(100));
    }
    return label;
}

static lv_obj_t *add_picture(place_t place, lv_obj_t *parent, const char *url, int size)
{
    const bui_host_t *host = &place.page->host;
    return host->picture ? host->picture(parent, url, size, host->user_data) : NULL;
}

static void add_icon(lv_obj_t *parent, const char *name, lv_color_t color)
{
    if (icon_of(name)) {
        ui_icon(parent, &bui_font_icons, color, icon_of(name));
    }
}

static void add_badge(lv_obj_t *parent, const cJSON *node)
{
    lv_color_t color = tone_of(node, UI_TEXT_2);
    lv_obj_t *badge = ui_box(parent);
    lv_obj_set_style_bg_color(badge, lv_color_mix(color, UI_BACKGROUND, LV_OPA_30), 0);
    lv_obj_set_style_bg_opa(badge, LV_OPA_COVER, 0);
    lv_obj_set_style_radius(badge, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_pad_hor(badge, 12, 0);
    lv_obj_set_style_pad_ver(badge, 2, 0);
    ui_text(badge, &ui_font_caption, color, text_of(node, "text"));
}

static lv_obj_t *add_disc(lv_obj_t *parent, int size, lv_color_t color)
{
    lv_obj_t *disc = ui_box(parent);
    lv_obj_set_size(disc, size, size);
    lv_obj_set_style_radius(disc, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(disc, color, 0);
    lv_obj_set_style_bg_opa(disc, LV_OPA_COVER, 0);
    return disc;
}

static void add_avatar(lv_obj_t *parent, const cJSON *node)
{
    char initials[9];
    bui_format_initials(initials, text_of(node, "name"));
    bool large = is(node, "size", "large");
    lv_obj_t *disc = add_disc(parent, large ? 96 : is(node, "size", "small") ? 48 : 64, UI_SURFACE_3);
    lv_obj_center(ui_text(disc, large ? &ui_font_title : &ui_font_caption, UI_TEXT, initials));
}

static lv_color_t parse_color(const char *text)
{
    return lv_color_hex(text[0] == '#' ? strtoul(text + 1, NULL, 16) : 0x484848);
}

// A typed value, as in key_value and trailing values
static void format_value(char *text, size_t size, const cJSON *value, bool sign)
{
    double number = number_of(value, "value", 0);
    if (is(value, "type", "number")) {
        bui_format_number(text, size, number, false);
    } else if (is(value, "type", "coins")) {
        bui_format_coins(text, size, number, sign);
    } else if (is(value, "type", "datetime")) {
        bui_format_date(text, size, text_of(value, "value"), is(value, "style", "date_time"));
    } else {
        lv_snprintf(text, size, "%s", text_of(value, "value"));
    }
}

// ---- Rows ----

static void add_leading(place_t place, lv_obj_t *row, const cJSON *leading)
{
    if (is(leading, "type", "image") && add_picture(place, row, text_of(leading, "url"), THUMBNAIL)) {
        return;
    }
    if (is(leading, "type", "avatar")) {
        add_avatar(row, leading);
    } else if (is(leading, "type", "colour")) {
        add_disc(row, 32, parse_color(text_of(leading, "colour")));
    } else if (leading) {
        add_icon(row, is(leading, "type", "image") ? "image" : text_of(leading, "icon"), tone_of(leading, UI_TEXT_2));
    }
}

// Gives way to the title when both are long
static void add_trailing_text(lv_obj_t *row, lv_color_t color, const char *text, bool below)
{
    if (below) {
        paragraph(row, &ui_font_caption, color, text, false);
        return;
    }
    lv_obj_t *label = ui_text(row, &ui_font_body, color, text);
    lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_DOTS);
    lv_obj_set_style_max_width(label, TRAILING, 0);
    lv_obj_set_style_max_height(label, lv_font_get_line_height(&ui_font_body), 0);
}

// `below`: on a line of its own under the subtitle, in small letters
static void add_trailing(lv_obj_t *row, const cJSON *trailing, bool below)
{
    char text[128];
    if (is(trailing, "type", "badge")) {
        add_badge(row, trailing);
    } else if (is(trailing, "type", "value")) {
        format_value(text, sizeof(text), get(trailing, "value"), true);
        add_trailing_text(row, UI_TEXT_2, text, below);
    } else if (trailing) {
        add_trailing_text(row, tone_of(trailing, UI_TEXT_2), text_of(trailing, "text"), below);
    }
}

static lv_obj_t *add_row(place_t place, lv_obj_t *group, const cJSON *node)
{
    const cJSON *action = get(node, "action"), *item;
    lv_obj_t *row = ui_row_box(group, action ? on_tap : NULL, action ? bind(place, group, node) : NULL);
    lv_obj_set_style_text_align(row, LV_TEXT_ALIGN_LEFT, 0); // also inside something centred
    add_leading(place, row, get(node, "leading"));
    lv_obj_t *middle = column(row, 2);
    lv_obj_set_flex_grow(middle, 1);
    paragraph(middle, &ui_font_body, UI_TEXT, text_of(node, "title"), false);
    if (text_of(node, "subtitle")[0]) {
        paragraph(middle, &ui_font_caption, UI_TEXT_2, text_of(node, "subtitle"), false);
    }
    if (cJSON_GetArraySize(get(node, "badges")) > 0) {
        lv_obj_t *badges = line(middle, UI_GAP_S);
        cJSON_ArrayForEach(item, get(node, "badges")) {
            add_badge(badges, item);
        }
    }
    // Next to a picture and a description there is no room for a third column of words. Values are
    // short and stay on the right, below each other.
    const cJSON *trailing = get(node, "trailing");
    if (trailing && !is(trailing, "type", "value") && get(node, "leading") && text_of(node, "subtitle")[0]) {
        lv_obj_t *last = line(middle, 0);
        lv_obj_set_style_pad_top(last, 6, 0);
        add_trailing(last, trailing, true);
    } else {
        add_trailing(row, trailing, false);
    }
    if (is(action, "type", "navigate")) {
        ui_icon(row, &ui_font_icons_32, UI_SURFACE_3, UI_ICON_FORWARD);
    } else if (is(action, "type", "open_url")) {
        add_icon(row, "external", UI_SURFACE_3);
    }
    return row;
}

static void draw_list(place_t place, lv_obj_t *parent, const cJSON *node)
{
    const cJSON *rows = get(node, "rows"), *row;
    const char *next = text_of(node, "next");
    if (cJSON_GetArraySize(rows) == 0 && !next[0]) {
        if (get(node, "empty")) {
            draw(place, parent, get(node, "empty"), false);
        }
        return;
    }
    lv_obj_t *group = ui_group(parent, NULL);
    cJSON_ArrayForEach(row, rows) {
        add_row(place, group, row);
    }
    if (next[0]) {
        // The next page opens as a page of its own. The action becomes part of the document, which owns it.
        cJSON *action = cJSON_AddObjectToObject((cJSON *)node, "action");
        cJSON_AddStringToObject(action, "type", "navigate");
        cJSON_AddStringToObject(action, "route", next);
        ui_row_action(group, "Show more", UI_BLUE, on_tap, bind(place, group, node));
    }
}

// ---- Buttons ----

static void draw_button(place_t place, lv_obj_t *parent, const cJSON *node, bool side_by_side)
{
    bool primary = is(node, "style", "primary"), plain = is(node, "style", "plain");
    lv_color_t color = is(node, "style", "destructive") ? UI_RED : plain ? UI_BLUE : UI_TEXT;
    lv_obj_t *button = ui_button(parent, text_of(node, "label"), primary ? UI_BLUE : UI_SURFACE_2, color, NULL, NULL);
    if (plain) {
        lv_obj_set_style_bg_opa(button, LV_OPA_TRANSP, 0);
    }
    lv_obj_t *label = lv_obj_get_child(button, 0);
    lv_label_set_long_mode(label, LV_LABEL_LONG_MODE_DOTS);
    lv_obj_set_style_max_width(label, 480 - 6 * UI_MARGIN, 0);
    lv_obj_set_style_max_height(label, lv_font_get_line_height(&ui_font_headline), 0);
    lv_obj_set_flex_flow(button, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(button, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_pad_column(button, UI_GAP_S, 0);
    if (icon_of(text_of(node, "icon"))) {
        add_icon(button, text_of(node, "icon"), color);
        lv_obj_move_to_index(label, 1);
    }
    if (!side_by_side) {
        lv_obj_set_width(button, lv_pct(100));
    }
    make_tappable(place, button, node);
}

static void draw_icon_button(place_t place, lv_obj_t *parent, const cJSON *node)
{
    const char *icon = icon_of(text_of(node, "icon"));
    if (icon == NULL) {
        draw_button(place, parent, node, true); // shows its label
        return;
    }
    lv_obj_t *button = ui_icon_button(parent, icon, 72, NULL, NULL);
    lv_obj_set_style_text_font(lv_obj_get_child(button, 0), &bui_font_icons, 0);
    make_tappable(place, button, node);
}

static void draw_link(place_t place, lv_obj_t *parent, const char *text, const cJSON *node, bool side_by_side)
{
    lv_obj_t *link = paragraph(parent, &ui_font_body, UI_BLUE, text, side_by_side);
    lv_obj_set_style_opa(link, LV_OPA_60, LV_STATE_PRESSED);
    lv_obj_set_ext_click_area(link, UI_GAP);
    make_tappable(place, link, node);
}

// ---- Inputs ----

static void set_input(page_t *page, const cJSON *form, const char *name, cJSON *value)
{
    cJSON *values = cJSON_GetObjectItemCaseSensitive(page->forms, text_of(form, "id"));
    if (values) {
        cJSON_DeleteItemFromObjectCaseSensitive(values, name);
        cJSON_AddItemToObject(values, name, value);
    } else {
        cJSON_Delete(value);
    }
}

// Makes an input known to bui_view_step()
static void add_input(place_t place, binding_t *binding, lv_obj_t *group)
{
    page_t *page = place.page;
    if (page->input_count < INPUTS && !flag(binding->node, "disabled")) {
        page->inputs[page->input_count++] = (input_t){binding, group};
    }
}

static void set_toggle(const binding_t *binding, bool on)
{
    set_input(binding->page, binding->form, text_of(binding->node, "name"), cJSON_CreateBool(on));
}

static void on_toggle(int on, void *user_data)
{
    set_toggle(user_data, on);
    on_edited(user_data);
}

static void draw_toggle(place_t place, lv_obj_t *parent, const cJSON *node)
{
    binding_t *binding = bind(place, parent, node);
    lv_obj_t *group = ui_group(parent, NULL);
    lv_obj_t *row = ui_row_switch(group, text_of(node, "label"), flag(node, "value"), on_toggle,
                                  binding);
    ui_set_enabled(row, !flag(node, "disabled"));
    add_input(place, binding, group);
    set_toggle(binding, flag(node, "value"));
}

static void on_choice(lv_event_t *event)
{
    binding_t *binding = lv_event_get_user_data(event); // `node` is the option
    lv_obj_t *chosen = lv_event_get_current_target_obj(event), *group = lv_obj_get_parent(chosen);
    for (int i = 0; i < lv_obj_get_child_count(group); i++) {
        lv_obj_t *row = lv_obj_get_child(group, i), *tick = lv_obj_get_user_data(row);
        if (tick) {
            lv_obj_set_hidden(tick, row != chosen);
        }
    }
    const char *name = lv_obj_get_user_data(group);
    set_input(binding->page, binding->form, name, cJSON_CreateString(text_of(binding->node, "value")));
    on_edited(binding);
}

static void draw_choice(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *group = ui_group(parent, text_of(node, "label"));
    lv_obj_set_user_data(group, (void *)text_of(node, "name"));
    add_input(place, bind(place, group, node), group);
    const cJSON *option;
    cJSON_ArrayForEach(option, get(node, "options")) {
        bool enabled = !flag(node, "disabled");
        lv_obj_t *row = ui_row_box(group, enabled ? on_choice : NULL, bind(place, group, option));
        lv_obj_t *label = paragraph(row, &ui_font_body, UI_TEXT, text_of(option, "label"), false);
        lv_obj_set_flex_grow(label, 1);
        ui_text(row, &ui_font_body, UI_TEXT_2, text_of(option, "detail"));
        lv_obj_t *tick = ui_icon(row, &ui_font_icons_32, UI_BLUE, UI_ICON_CHECK);
        lv_obj_set_hidden(tick, !get(node, "value") || !is(node, "value", text_of(option, "value")));
        lv_obj_set_user_data(row, tick);
        if (!enabled) {
            lv_obj_set_style_opa(row, LV_OPA_40, 0);
        }
    }
    if (get(node, "value")) {
        set_input(place.page, place.form, text_of(node, "name"), cJSON_Duplicate(get(node, "value"), false));
    }
}

// Returns false at either end
static bool step(binding_t *binding, int direction)
{
    const cJSON *node = binding->node;
    const char *name = text_of(node, "name");
    const cJSON *values = get(binding->page->forms, text_of(binding->form, "id"));
    double low = number_of(node, "min", 0), high = number_of(node, "max", 0);
    double value = number_of(values, name, number_of(node, "value", low)) + direction * number_of(node, "step", 1);
    char text[32];
    if (value < low || value > high) {
        return false;
    }
    set_input(binding->page, binding->form, name, cJSON_CreateNumber(value));
    bui_format_number(text, sizeof(text), value, false);
    lv_label_set_text(binding->label, text);
    return true;
}

static void on_step(lv_event_t *event, int direction)
{
    binding_t *binding = lv_event_get_user_data(event);
    if (step(binding, direction)) {
        on_edited(binding);
    }
}

static void on_minus(lv_event_t *event) { on_step(event, -1); }
static void on_plus(lv_event_t *event) { on_step(event, 1); }

static void draw_stepper(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *group = ui_group(parent, NULL);
    lv_obj_t *row = ui_row_box(group, NULL, NULL);
    binding_t *binding = bind(place, row, node);
    add_input(place, binding, group);
    lv_obj_set_flex_grow(paragraph(row, &ui_font_body, UI_TEXT, text_of(node, "label"), false), 1);
    lv_obj_t *minus = ui_icon_button(row, UI_ICON_MINUS, 64, on_minus, binding);
    binding->label = ui_text(row, &ui_font_headline, UI_TEXT, "");
    lv_obj_set_style_min_width(binding->label, 56, 0);
    lv_obj_set_style_text_align(binding->label, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_t *plus = ui_icon_button(row, UI_ICON_PLUS, 64, on_plus, binding);
    ui_set_enabled(minus, !flag(node, "disabled"));
    ui_set_enabled(plus, !flag(node, "disabled"));
    step(binding, 0);
}

// There is no keyboard yet, so a text can be read and is submitted unchanged.
static void draw_text_input(place_t place, lv_obj_t *parent, const cJSON *node)
{
    const char *value = text_of(node, "value");
    lv_obj_t *box = card(parent);
    paragraph(box, &ui_font_caption, UI_TEXT_2, text_of(node, "label"), false);
    paragraph(box, &ui_font_body, value[0] ? UI_TEXT : UI_TEXT_2, value[0] ? value : text_of(node, "placeholder"), false);
    if (get(node, "help")) {
        paragraph(box, &ui_font_caption, UI_TEXT_2, text_of(node, "help"), false);
    }
    set_input(place.page, place.form, text_of(node, "name"), cJSON_CreateString(value));
}

static void draw_form(place_t place, lv_obj_t *parent, const cJSON *node)
{
    if (get(place.page->forms, text_of(node, "id")) == NULL) {
        cJSON_AddObjectToObject(place.page->forms, text_of(node, "id"));
    }
    place.form = node;
    draw_children(place, column(parent, UI_GAP), get(node, "children"), false);
}

// ---- Content ----

static void draw_rich_text(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *group = lv_spangroup_create(parent);
    lv_obj_set_width(group, lv_pct(100));
    const cJSON *item;
    cJSON_ArrayForEach(item, get(node, "spans")) {
        lv_span_t *span = lv_spangroup_add_span(group);
        lv_span_set_text(span, text_of(item, "text"));
        lv_style_set_text_font(lv_span_get_style(span), flag(item, "bold") ? &ui_font_headline : font_of(node));
        lv_style_set_text_color(lv_span_get_style(span), get(item, "link") ? UI_BLUE : tone_of(node, UI_TEXT));
    }
    lv_spangroup_refresh(group);
    // Words in the middle of a text are too small to hit, so links are repeated below it
    cJSON_ArrayForEach(item, get(node, "spans")) {
        if (get(item, "link")) {
            cJSON *target = (cJSON *)item;
            if (get(item, "action") == NULL) {
                cJSON_AddItemReferenceToObject(target, "action", (cJSON *)get(item, "link"));
            }
            draw_link(place, parent, text_of(item, "text"), item, false);
        }
    }
}

static void draw_key_value(lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *box = column(parent, UI_GAP_S);
    const cJSON *item;
    cJSON_ArrayForEach(item, get(node, "items")) {
        const cJSON *value = get(item, "value");
        char text[256];
        format_value(text, sizeof(text), value, false);
        lv_obj_t *pair = line(box, UI_GAP_S);
        lv_obj_set_flex_align(pair, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_START);
        paragraph(pair, &ui_font_body, UI_TEXT_2, text_of(item, "label"), true);
        if (is(value, "type", "colour")) {
            add_disc(pair, 32, parse_color(text));
        } else {
            paragraph(pair, &ui_font_body, UI_TEXT, text, true);
        }
    }
}

// The large digits have few characters
static const lv_font_t *ring_font(const char *text)
{
    return strspn(text, "0123456789%+,-./: hms") == strlen(text) ? &ui_font_number : &ui_font_title;
}

static void draw_progress(lv_obj_t *parent, const cJSON *node)
{
    double max = number_of(node, "max", 100), value = number_of(node, "value", 0);
    double part = max > 0 ? LV_CLAMP(0, value / max, 1) : 0;
    lv_color_t color = is(node, "tone", "neutral") ? UI_TEXT_2 : tone_of(node, UI_BLUE);
    const char *label = text_of(node, "label"), *caption = text_of(node, "caption");
    lv_obj_t *box = column(parent, UI_GAP_S);
    if (is(node, "style", "ring")) {
        lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_t *ring = ui_ring(box, RING, 18, color);
        ui_ring_set(ring, part * 1000, false);
        lv_obj_center(ui_text(ring, ring_font(label), UI_TEXT, label));
        lv_obj_align(ui_text(ring, &ui_font_caption, UI_TEXT_2, caption), LV_ALIGN_CENTER, 0, 54);
        return;
    }
    if (label[0] || caption[0]) {
        lv_obj_t *texts = line(box, UI_GAP);
        lv_obj_set_flex_align(texts, LV_FLEX_ALIGN_SPACE_BETWEEN, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_START);
        paragraph(texts, &ui_font_body, UI_TEXT, label, true);
        paragraph(texts, &ui_font_caption, UI_TEXT_2, caption, true);
    }
    lv_obj_t *track = ui_box(box);
    lv_obj_set_size(track, lv_pct(100), 14);
    lv_obj_set_style_radius(track, LV_RADIUS_CIRCLE, 0);
    lv_obj_set_style_bg_color(track, UI_SURFACE_2, 0);
    lv_obj_set_style_bg_opa(track, LV_OPA_COVER, 0);
    if (part > 0) {
        lv_obj_t *fill = ui_box(track);
        lv_obj_set_size(fill, lv_pct(LV_MAX(part * 100, 1)), 14);
        lv_obj_set_style_min_width(fill, 14, 0);
        lv_obj_set_style_radius(fill, LV_RADIUS_CIRCLE, 0);
        lv_obj_set_style_bg_color(fill, color, 0);
        lv_obj_set_style_bg_opa(fill, LV_OPA_COVER, 0);
    }
}

static void follow(place_t place, const cJSON *node, lv_obj_t *object)
{
    page_t *page = place.page;
    if (page->live_count < LIVE) {
        page->live[page->live_count++] = (live_t){.node = node, .object = object};
    } else {
        ESP_LOGW(TAG, "too many live components");
    }
}

// Highest in the middle, every second column a little lower, like the web's
static void set_meter(const page_t *page, const cJSON *node, lv_obj_t *meter)
{
    const cJSON *value = value_of(page, node, "value");
    double max = number_of(node, "max", 100);
    float part = max > 0 && cJSON_IsNumber(value) ? LV_CLAMP(0, value->valuedouble / max, 1) : 0;
    for (int i = 0; i < METER; i++) {
        float from_middle = LV_ABS(i - METER / 2) / (METER / 2 + 1.0f);
        float high = cosf(from_middle * 1.5708f) * (i % 2 ? 0.7f : 1) * part * METER_HIGH;
        lv_obj_set_height(lv_obj_get_child(meter, i), LV_MAX((int)high, METER_LOW));
    }
}

static void draw_meter(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_color_t color = is(node, "tone", "neutral") ? UI_TEXT_2 : tone_of(node, UI_BLUE);
    lv_obj_t *meter = ui_box(parent);
    lv_obj_set_size(meter, lv_pct(100), METER_HIGH);
    lv_obj_set_flex_flow(meter, LV_FLEX_FLOW_ROW);
    lv_obj_set_flex_align(meter, LV_FLEX_ALIGN_SPACE_EVENLY, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    for (int i = 0; i < METER; i++) {
        lv_obj_t *column = ui_box(meter);
        lv_obj_set_width(column, METER_LOW);
        lv_obj_set_style_radius(column, LV_RADIUS_CIRCLE, 0);
        lv_obj_set_style_bg_color(column, color, 0);
        lv_obj_set_style_bg_opa(column, LV_OPA_COVER, 0);
    }
    set_meter(place.page, node, meter);
    if (is_live(node, "value")) {
        follow(place, node, meter);
    }
}

// A line in the direction of its own script. The last child of a transcript is always the open words
static void fill_transcript(const page_t *page, const cJSON *node, lv_obj_t *box)
{
    lv_obj_clean(box);
    const cJSON *line;
    char last[8] = "";
    cJSON_ArrayForEach(line, value_of(page, node, "lines")) {
        char at[8] = "";
        if (text_of(line, "at")[0]) {
            bui_format_time(at, sizeof(at), text_of(line, "at"), utc_offset);
        }
        if (at[0] && strcmp(at, last) != 0) { // once for each minute: there is little room beside the words
            paragraph(box, &ui_font_caption, UI_TEXT_2, at, false);
            strcpy(last, at);
        }
        paragraph(box, &ui_font_body, UI_TEXT, text_of(line, "text"), false);
    }
    paragraph(box, &ui_font_body, UI_TEXT_2, "", false);
}

static void set_open_words(const page_t *page, const cJSON *node, lv_obj_t *box)
{
    lv_obj_t *label = lv_obj_get_child(box, -1);
    const char *open = cJSON_GetStringValue(value_of(page, node, "open"));
    const char *text = open && open[0] ? open : lv_obj_get_child_count(box) == 1 ? text_of(node, "empty") : "";
    lv_obj_set_hidden(label, text[0] == '\0');
    uint32_t sum = 5381; // of the words, kept with the label, whose own text has its letters joined already
    for (const char *c = text; *c; c++) {
        sum = sum * 33 + (uint8_t)*c;
    }
    char *shown = lv_obj_get_user_data(label) == (void *)(uintptr_t)sum ? NULL : bui_format_rtl(text);
    if (shown) {
        lv_label_set_text(label, shown);
        suit_script(label, text);
        lv_obj_set_user_data(label, (void *)(uintptr_t)sum);
    }
    free(shown);
}

static void draw_transcript(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *box = column(parent, UI_GAP_S);
    fill_transcript(place.page, node, box);
    set_open_words(place.page, node, box);
    if (is_live(node, "lines") || is_live(node, "open")) {
        follow(place, node, box);
        live_t *live = &place.page->live[place.page->live_count - 1];
        if (live->object == box) {
            live->shown = cJSON_PrintUnformatted(value_of(place.page, node, "lines"));
        }
    }
}

static void forget_live(page_t *page)
{
    for (int i = 0; i < page->live_count; i++) {
        cJSON_free(page->live[i].shown);
    }
    page->live_count = 0;
}

// The button of a banner or an empty state has no `type`
static void draw_optional_button(place_t place, lv_obj_t *parent, const cJSON *node)
{
    if (get(node, "button")) {
        draw_button(place, parent, get(node, "button"), false);
    }
}

static void draw_banner(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_color_t color = tone_of(node, UI_TEXT);
    lv_obj_t *box = card(parent);
    lv_obj_set_style_bg_color(box, lv_color_mix(color, UI_SURFACE, LV_OPA_20), 0);
    if (get(node, "title")) {
        paragraph(box, &ui_font_headline, color, text_of(node, "title"), false);
    }
    paragraph(box, &ui_font_body, get(node, "title") ? UI_TEXT : color, text_of(node, "text"), false);
    draw_optional_button(place, box, node);
}

static void draw_empty_state(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *box = column(parent, UI_GAP);
    lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_text_align(box, LV_TEXT_ALIGN_CENTER, 0);
    lv_obj_set_style_pad_ver(box, UI_MARGIN, 0);
    add_icon(box, text_of(node, "icon"), UI_TEXT_2);
    paragraph(box, &ui_font_headline, UI_TEXT, text_of(node, "title"), false);
    if (get(node, "message")) {
        paragraph(box, &ui_font_body, UI_TEXT_2, text_of(node, "message"), false);
    }
    draw_optional_button(place, box, node);
}

// Shows the description of pictures that the host does not have
static void draw_image(place_t place, lv_obj_t *parent, const cJSON *node)
{
    if (add_picture(place, parent, text_of(node, "url"), place.in_grid ? TILE : PICTURE)) {
        return;
    }
    lv_obj_t *box = card(parent);
    lv_obj_set_flex_align(box, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
    lv_obj_set_style_text_align(box, LV_TEXT_ALIGN_CENTER, 0);
    if (get(node, "placeholder")) {
        lv_obj_set_style_bg_color(box, parse_color(text_of(node, "placeholder")), 0);
    }
    add_icon(box, "image", UI_TEXT);
    paragraph(box, &ui_font_caption, UI_TEXT, text_of(node, "alt"), false);
}

// ---- Layout ----

static bool is_grid(const cJSON *node)
{
    return flag(node, "wrap") && is(cJSON_GetArrayItem(get(node, "children"), 0), "type", "card");
}

// Cards in a line that wraps are tiles, three to a line, as on the home screen
static void draw_grid(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *box = line(parent, 0);
    lv_obj_set_style_pad_row(box, UI_MARGIN, 0);
    lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_START);
    place.in_grid = true;
    const cJSON *card;
    cJSON_ArrayForEach(card, get(node, "children")) {
        lv_obj_t *tile = column(box, UI_GAP_S);
        lv_obj_set_width(tile, COLUMN);
        lv_obj_set_flex_align(tile, LV_FLEX_ALIGN_START, LV_FLEX_ALIGN_CENTER, LV_FLEX_ALIGN_CENTER);
        lv_obj_set_style_text_align(tile, LV_TEXT_ALIGN_CENTER, 0);
        lv_obj_set_style_opa(tile, LV_OPA_60, LV_STATE_PRESSED);
        make_tappable(place, tile, card);
        draw_children(place, tile, get(card, "children"), false);
    }
}

static void draw_stack(place_t place, lv_obj_t *parent, const cJSON *node)
{
    bool centre = is(node, "align", "centre"), end = is(node, "align", "end");
    lv_flex_align_t align = centre ? LV_FLEX_ALIGN_CENTER : end ? LV_FLEX_ALIGN_END : LV_FLEX_ALIGN_START;
    lv_obj_t *box;
    if (is(node, "type", "hstack")) {
        box = line(parent, spacing_of(node));
        lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, align, LV_FLEX_ALIGN_START);
        draw_children(place, box, get(node, "children"), true);
    } else {
        box = column(parent, spacing_of(node));
        lv_obj_set_flex_align(box, LV_FLEX_ALIGN_START, align, align);
        if (centre || end) {
            lv_obj_set_style_text_align(box, centre ? LV_TEXT_ALIGN_CENTER : LV_TEXT_ALIGN_RIGHT, 0);
        }
        draw_children(place, box, get(node, "children"), false);
    }
}

static void draw_section(place_t place, lv_obj_t *parent, const cJSON *node)
{
    lv_obj_t *box = column(parent, UI_GAP_S);
    // In line with what follows: the text inside a card is further to the right
    const cJSON *first = cJSON_GetArrayItem(get(node, "children"), 0);
    int indent = is(first, "type", "text") || is(first, "type", "rich_text") || is(first, "type", "key_value")
                     || is(first, "type", "vstack") || is(first, "type", "hstack") ? 0 : UI_MARGIN;
    if (get(node, "title")) {
        lv_obj_set_style_pad_left(ui_text(box, &ui_font_caption, UI_TEXT_2, text_of(node, "title")), indent, 0);
    }
    draw_children(place, box, get(node, "children"), false);
    if (get(node, "footer")) {
        lv_obj_set_style_pad_hor(paragraph(box, &ui_font_caption, UI_TEXT_2, text_of(node, "footer"), false),
                                 indent, 0);
    }
}

static void draw_fallback(place_t place, lv_obj_t *parent, const cJSON *node, bool side_by_side)
{
    const cJSON *fallback = get(node, "fallback");
    if (fallback) {
        draw(place, parent, fallback, side_by_side);
    } else {
        ESP_LOGW(TAG, "no component '%s'", text_of(node, "type"));
        paragraph(parent, &ui_font_caption, UI_TEXT_2, UPDATE, side_by_side);
    }
}

static void draw(place_t place, lv_obj_t *parent, const cJSON *node, bool side_by_side)
{
    static const char *const small[] = {"text",        "badge",  "avatar",      "button",  "icon_button", "link",
                                        "coin_amount", "spacer", "colour_swatch", "divider", "hidden",      NULL};
    const char *type = text_of(node, "type");
    if (++place.depth > MAX_DEPTH) {
        ESP_LOGW(TAG, "nested too deeply");
        return;
    }
    if (side_by_side && !is_any(type, small)) {
        // Everything else is as wide as its parent, so next to others it shares the room that is left
        parent = column(parent, 0);
        lv_obj_set_width(parent, SIDE);
        lv_obj_set_style_min_width(parent, SIDE, 0);
        lv_obj_set_flex_grow(parent, 1);
        side_by_side = false;
    }

    char text[64];
    if (strcmp(type, "hstack") == 0 && is_grid(node)) {
        draw_grid(place, parent, node);
    } else if (strcmp(type, "vstack") == 0 || strcmp(type, "hstack") == 0) {
        draw_stack(place, parent, node);
    } else if (strcmp(type, "section") == 0) {
        draw_section(place, parent, node);
    } else if (strcmp(type, "list") == 0) {
        draw_list(place, parent, node);
    } else if (strcmp(type, "row") == 0) {
        add_row(place, ui_group(parent, NULL), node);
    } else if (strcmp(type, "card") == 0) {
        lv_obj_t *box = card(parent);
        lv_obj_set_style_bg_color(box, UI_SURFACE_2, LV_STATE_PRESSED);
        make_tappable(place, box, node);
        draw_children(place, box, get(node, "children"), false);
    } else if (strcmp(type, "spacer") == 0) {
        lv_obj_t *spacer = ui_box(parent);
        lv_obj_set_size(spacer, 1, 1);
        if (side_by_side) {
            lv_obj_set_flex_grow(spacer, 1);
        }
    } else if (strcmp(type, "divider") == 0) {
        lv_obj_t *divider = ui_box(parent);
        lv_obj_set_size(divider, side_by_side ? 2 : lv_pct(100), side_by_side ? 32 : 2);
        lv_obj_set_style_bg_color(divider, UI_SURFACE_2, 0);
        lv_obj_set_style_bg_opa(divider, LV_OPA_COVER, 0);
    } else if (strcmp(type, "text") == 0) {
        paragraph(parent, font_of(node), tone_of(node, UI_TEXT), text_of(node, "text"), side_by_side);
    } else if (strcmp(type, "rich_text") == 0) {
        draw_rich_text(place, parent, node);
    } else if (strcmp(type, "image") == 0) {
        draw_image(place, parent, node);
    } else if (strcmp(type, "badge") == 0) {
        add_badge(parent, node);
    } else if (strcmp(type, "avatar") == 0) {
        add_avatar(parent, node);
    } else if (strcmp(type, "key_value") == 0) {
        draw_key_value(parent, node);
    } else if (strcmp(type, "progress") == 0) {
        draw_progress(parent, node);
    } else if (strcmp(type, "meter") == 0) {
        draw_meter(place, parent, node);
    } else if (strcmp(type, "transcript") == 0) {
        draw_transcript(place, parent, node);
    } else if (strcmp(type, "coin_amount") == 0) {
        bui_format_coins(text, sizeof(text), number_of(node, "amount", 0), flag(node, "signed"));
        paragraph(parent, font_of(node), tone_of(node, UI_TEXT), text, side_by_side);
    } else if (strcmp(type, "colour_swatch") == 0) {
        lv_obj_t *swatch = line(parent, UI_GAP_S);
        if (side_by_side) {
            lv_obj_set_width(swatch, LV_SIZE_CONTENT);
        }
        add_disc(swatch, 32, parse_color(text_of(node, "colour")));
        ui_text(swatch, &ui_font_body, UI_TEXT, text_of(node, get(node, "label") ? "label" : "colour"));
    } else if (strcmp(type, "empty_state") == 0) {
        draw_empty_state(place, parent, node);
    } else if (strcmp(type, "banner") == 0) {
        draw_banner(place, parent, node);
    } else if (strcmp(type, "button") == 0) {
        draw_button(place, parent, node, side_by_side);
    } else if (strcmp(type, "icon_button") == 0) {
        draw_icon_button(place, parent, node);
    } else if (strcmp(type, "link") == 0) {
        draw_link(place, parent, text_of(node, "label"), node, side_by_side);
    } else if (strcmp(type, "form") == 0) {
        draw_form(place, parent, node);
    } else if (strcmp(type, "text_field") == 0 || strcmp(type, "text_area") == 0) {
        draw_text_input(place, parent, node);
    } else if (strcmp(type, "choice") == 0) {
        draw_choice(place, parent, node);
    } else if (strcmp(type, "toggle") == 0) {
        draw_toggle(place, parent, node);
    } else if (strcmp(type, "stepper") == 0) {
        draw_stepper(place, parent, node);
    } else if (strcmp(type, "hidden") == 0) {
        set_input(place.page, place.form, text_of(node, "name"), cJSON_Duplicate(get(node, "value"), true));
    } else {
        draw_fallback(place, parent, node, side_by_side); // also for `native`: there are no islands here
    }
}

static void draw_children(place_t place, lv_obj_t *parent, const cJSON *children, bool side_by_side)
{
    lv_obj_t *group = NULL; // neighbouring rows share a card
    const cJSON *node;
    cJSON_ArrayForEach(node, children) {
        if (is(node, "type", "row") && !side_by_side) {
            group = group ? group : ui_group(parent, NULL);
            add_row(place, group, node);
        } else {
            group = NULL;
            draw(place, parent, node, side_by_side);
        }
    }
}

// ---- Page ----

static const input_t *find_input(const page_t *page, const char *name)
{
    for (int i = 0; name[0] && i < page->input_count; i++) {
        if (is(page->inputs[i].binding->node, "name", name)) {
            return &page->inputs[i];
        }
    }
    return NULL;
}

static void show_selected(page_t *page, bool scroll)
{
    const input_t *selected = find_input(page, page->selected);
    for (int i = 0; i < page->input_count; i++) {
        lv_obj_t *group = page->inputs[i].group;
        lv_obj_set_style_outline_width(group, &page->inputs[i] == selected ? 4 : 0, 0);
        lv_obj_set_style_outline_pad(group, -4, 0); // inside, as anything around the card would be cut off
        lv_obj_set_style_outline_color(group, UI_BLUE, 0);
    }
    if (selected && scroll) {
        lv_obj_scroll_to_view_recursive(selected->group, LV_ANIM_ON);
    }
}

void bui_view_select_next(bui_view_t *page)
{
    const input_t *selected = find_input(page, page->selected);
    int next = selected ? selected - page->inputs + 1 : 0;
    strlcpy(page->selected, next < page->input_count ? text_of(page->inputs[next].binding->node, "name") : "",
            sizeof(page->selected));
    show_selected(page, true);
}

bool bui_view_step(bui_view_t *page, const char *name, int by)
{
    const input_t *input = find_input(page, name && name[0] ? name : page->selected);
    if (input == NULL) {
        return false;
    }
    binding_t *binding = input->binding;
    const cJSON *node = binding->node;
    const cJSON *value = get(get(page->forms, text_of(binding->form, "id")), text_of(node, "name"));
    lv_obj_t *row = NULL; // to press, for what is not a stepper
    if (is(node, "type", "stepper")) {
        if (step(binding, by)) {
            on_edited(binding);
        }
    } else if (is(node, "type", "toggle")) {
        row = by && cJSON_IsTrue(value) != (by > 0) ? lv_obj_get_child(input->group, 0) : NULL;
    } else {
        const char *chosen = cJSON_GetStringValue(value);
        const cJSON *options = get(node, "options"), *option;
        int count = cJSON_GetArraySize(options), place = by > 0 ? -1 : count, i = 0;
        cJSON_ArrayForEach(option, options) {
            place = chosen && is(option, "value", chosen) ? i : place;
            i++;
        }
        place += by;
        row = by && place >= 0 && place < count ? lv_obj_get_child(input->group, 2 * place) // lines between them
                                                  : NULL;
    }
    if (row) {
        lv_obj_send_event(row, LV_EVENT_CLICKED, NULL);
    }
    return true;
}

static void on_deleted(lv_event_t *event)
{
    page_t *page = lv_event_get_user_data(event);
    forget_live(page);
    cJSON_Delete(page->document);
    cJSON_Delete(page->forms);
    free(page);
}

bui_view_t *bui_view_create(lv_obj_t *content, const bui_host_t *host)
{
    page_t *page = calloc(1, sizeof(*page));
    LV_ASSERT_MALLOC(page);
    page->content = content;
    page->host = *host;
    lv_obj_add_event_cb(content, on_deleted, LV_EVENT_DELETE, page);
    return page;
}

static bool is_screen(const cJSON *document)
{
    return text_of(document, "id")[0] && text_of(document, "route")[0] && get(document, "presentation");
}

bool bui_view_show(bui_view_t *page, cJSON *document)
{
    if (!is_screen(document)) {
        cJSON_Delete(document);
        return false;
    }
    int scrolled = lv_obj_get_scroll_y(page->content);
    bool first = page->document == NULL;
    lv_obj_clean(page->content); // before the document, which its objects refer to
    forget_live(page);
    cJSON_Delete(page->document);
    cJSON_Delete(page->forms);
    page->document = document;
    page->forms = cJSON_CreateObject();
    page->edited = false;
    page->input_count = 0;
    ui_page_set_title(page->content, text_of(document, "title"));

    // The screen is too small to keep the toolbar and the footer in view
    place_t place = {.page = page};
    draw_children(place, page->content, get(document, "body"), false);
    if (cJSON_GetArraySize(get(document, "toolbar"))) {
        draw_children(place, line(page->content, UI_GAP), get(document, "toolbar"), true);
    }
    draw_children(place, page->content, get(document, "footer"), false);
    lv_obj_update_layout(page->content);
    lv_obj_scroll_to_y(page->content, scrolled, LV_ANIM_OFF);
    for (int i = 0; first && i < page->live_count; i++) { // what is said now is at the end
        page->behind |= is(page->live[i].node, "type", "transcript");
    }
    show_selected(page, false);
    return true;
}

// Whoever reads the end goes on reading the end when something is added
void bui_view_follow(bui_view_t *page)
{
    bool at_end = page->live_count && lv_obj_get_scroll_bottom(page->content) < AT_END, longer = false;
    bool read = ++page->beats % READ_EVERY == 0;
    for (int i = 0; i < page->live_count; i++) {
        live_t *live = &page->live[i];
        if (is(live->node, "type", "meter")) {
            set_meter(page, live->node, live->object);
            continue;
        }
        if (!read) {
            continue;
        }
        int height = lv_obj_get_height(live->object);
        char *lines = cJSON_PrintUnformatted(value_of(page, live->node, "lines"));
        if (lines && (live->shown == NULL || strcmp(lines, live->shown) != 0)) {
            fill_transcript(page, live->node, live->object);
            cJSON_free(live->shown);
            live->shown = lines;
            lines = NULL;
        }
        cJSON_free(lines);
        set_open_words(page, live->node, live->object);
        lv_obj_update_layout(live->object);
        longer |= lv_obj_get_height(live->object) != height;
    }
    page->behind |= at_end && longer;
    if (page->behind && !lv_obj_is_scrolling(page->content)) {
        page->behind = false;
        lv_obj_scroll_to_y(page->content, LV_COORD_MAX, LV_ANIM_ON);
    }
}

bool bui_view_is_edited(const bui_view_t *page)
{
    return page->edited;
}

bool bui_page_push(const char *json, size_t size, bui_action_cb_t on_action, void *user_data)
{
    cJSON *document = cJSON_ParseWithLength(json, size);
    if (!is_screen(document)) {
        cJSON_Delete(document);
        return false;
    }
    return bui_view_show(bui_view_create(ui_page_push(""), &(bui_host_t){.on_action = on_action, .user_data = user_data}), document);
}
