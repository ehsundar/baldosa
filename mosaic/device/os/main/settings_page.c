// System settings: installed apps, then what box offers for the device.
#include <stdint.h>
#include <stdio.h>
#include "apps.h"
#include "box_system.h"
#include "pages.h"

static lv_obj_t *section; // holds the list of apps, valid while the page exists

static void on_deleted(lv_event_t *event)
{
    section = NULL;
}

static void on_app(lv_event_t *event)
{
    app_page_open(apps_get((intptr_t)lv_event_get_user_data(event)));
}

void settings_page_refresh(void)
{
    if (section == NULL) {
        return;
    }
    lv_obj_clean(section);
    lv_obj_t *group = ui_group(section, "Apps");
    char text[24];
    for (int i = 0; i < apps_count(); i++) {
        snprintf(text, sizeof(text), "%d KB", (apps_get(i)->size + 1023) / 1024);
        ui_row(group, apps_get(i)->name, text, on_app, (void *)(intptr_t)i);
    }
    snprintf(text, sizeof(text), "%.1f MB", apps_free_kb() / 1024.0);
    ui_row(group, "Free storage", text, NULL, NULL);
}

void settings_page_open(void)
{
    lv_obj_t *page = ui_page_push("Settings");
    section = ui_box(page);
    lv_obj_set_width(section, lv_pct(100));
    lv_obj_add_event_cb(section, on_deleted, LV_EVENT_DELETE, NULL);
    settings_page_refresh();
    box_settings_add(page);
}
