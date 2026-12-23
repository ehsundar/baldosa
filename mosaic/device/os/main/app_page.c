// Page of one app, opened from the store and from the settings.
#include <stdio.h>
#include "apps.h"
#include "box_system.h"
#include "esp_heap_caps.h"
#include "loader.h"
#include "pages.h"
#include "store.h"

static manifest_t *shown; // what the page was opened with
static lv_obj_t *content, *button;

static void on_deleted(lv_event_t *event)
{
    content = button = NULL;
}

static void on_open(lv_event_t *event) { loader_open(shown->id); }

static void on_get(lv_event_t *event)
{
    store_install(shown->id);
    app_page_show_progress();
}

static void delete_app(void *unused)
{
    apps_remove(shown->id);
}

static void on_delete(lv_event_t *event)
{
    ui_confirm("Delete app?", "This also deletes everything the app has saved.", "Delete", delete_app, NULL);
}

static lv_obj_t *add_button(const char *text, lv_event_cb_t on_click)
{
    lv_obj_t *added = ui_button(content, text, UI_BLUE, UI_TEXT, on_click, NULL);
    lv_obj_set_width(added, lv_pct(100));
    return added;
}

void app_page_show_progress(void)
{
    int percent = button ? store_progress(shown->id) : -1;
    if (percent >= 0) {
        ui_set_enabled(button, false);
        lv_label_set_text_fmt(lv_obj_get_child(button, 0), percent ? "Installing %d%%" : "Installing", percent);
    }
}

void app_page_refresh(void)
{
    if (content == NULL) {
        return;
    }
    const manifest_t *installed = apps_find(shown->id);
    const manifest_t *offered = store_find(shown->id);
    const manifest_t *app = offered ? offered : installed;
    if (app == NULL) { // just deleted, and not in the store
        content = button = NULL;
        ui_nav_pop();
        return;
    }
    bool is_new = offered && (!installed || offered->version > installed->version);
    lv_obj_clean(content);
    button = NULL;

    lv_obj_t *top = ui_box(content);
    lv_obj_set_width(top, lv_pct(100));
    lv_obj_center(tile_create(top, 112, lv_color_hex(app->color), app->icon));
    lv_obj_t *summary = ui_text(content, &ui_font_body, UI_TEXT_2, app->summary);
    lv_obj_set_width(summary, lv_pct(100));
    lv_obj_set_style_text_align(summary, LV_TEXT_ALIGN_CENTER, 0);

    if (is_new && !manifest_is_compatible(offered)) {
        lv_obj_t *note = ui_text(content, &ui_font_caption, UI_ORANGE, "This version does not fit your system.");
        lv_obj_set_width(note, lv_pct(100));
        lv_obj_set_style_text_align(note, LV_TEXT_ALIGN_CENTER, 0);
    } else if (is_new) {
        button = add_button(installed ? "Update" : "Get", on_get);
    }
    if (installed) {
        lv_obj_t *open = add_button("Open", on_open);
        if (button) {
            lv_obj_set_style_bg_color(open, UI_SURFACE_2, 0);
        }
    }

    lv_obj_t *group = ui_group(content, NULL);
    char text[16];
    snprintf(text, sizeof(text), "%d", app->version);
    ui_row(group, "Version", text, NULL, NULL);
    snprintf(text, sizeof(text), "%d KB", (app->size + 1023) / 1024);
    ui_row(group, "Size", text, NULL, NULL);
    if (installed) {
        ui_row_action(ui_group(content, NULL), "Delete app", UI_RED, on_delete, NULL);
    }
    app_page_show_progress();
}

void app_page_open(const manifest_t *app)
{
    if (shown == NULL) {
        shown = heap_caps_malloc(sizeof(*shown), MALLOC_CAP_SPIRAM);
    }
    *shown = *app;
    content = ui_page_push(app->name);
    lv_obj_add_event_cb(content, on_deleted, LV_EVENT_DELETE, NULL);
    app_page_refresh();
}
