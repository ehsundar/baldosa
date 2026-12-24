#include "timekeeper.h"

#include <stdio.h>
#include <string.h>
#include "box_system.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "runtime.h"
#include "wifi.h"
#include "zone.h"

#define CHECK_MS  20000
#define TOLERATED 2 // seconds
#define UNKNOWN   INT32_MIN

// Kept in the shared settings
#define ON     "auto_time"
#define PLACE  "zone"       // "London,GB"
#define CHOSEN "zone_mine"  // by the user, so another country does not change it
#define COUNTRY "country"
#define OFFSET "utc_offset" // that the clock has now, so that summer time also begins without a network

static const char *TAG = "time";
static bool on;
static const zone_t *zone;
static char country[3];
static int64_t utc_at_zero; // UTC when the device started, in microseconds, or 0 if nobody has said

static bool get_utc(int64_t *utc)
{
    int offset = box_shared_get_int(OFFSET, UNKNOWN);
    if (utc_at_zero) {
        *utc = (utc_at_zero + esp_timer_get_time()) / 1000000;
    } else if (box_clock_is_set() && offset != UNKNOWN) {
        *utc = time(NULL) - offset;
    } else {
        return false;
    }
    return true;
}

int64_t box_clock_utc(void)
{
    int64_t utc;
    return get_utc(&utc) ? utc : 0;
}

static void apply(void)
{
    int64_t utc;
    if (!on || zone == NULL || !get_utc(&utc)) {
        return;
    }
    int offset = zone_offset(zone->rule, utc);
    time_t local = utc + offset;
    int64_t wrong = local - time(NULL);
    if (!box_clock_is_set() || wrong > TOLERATED || wrong < -TOLERATED) {
        struct tm fields;
        gmtime_r(&local, &fields); // the system's clock has local time, see box_clock.c
        box_clock_set(fields);
        ESP_LOGI(TAG, "set to %02d:%02d in %s", fields.tm_hour, fields.tm_min, zone->place);
        runtime_refresh();
    }
    if (box_shared_get_int(OFFSET, UNKNOWN) != offset) {
        box_shared_set_int(OFFSET, offset);
    }
}

static void on_check(lv_timer_t *timer) { apply(); }

static void set_zone(const zone_t *next, bool by_user)
{
    char text[48] = "";
    if (next) {
        snprintf(text, sizeof(text), "%s,%s", next->place, next->country);
    }
    zone = next;
    box_shared_set_text(PLACE, text);
    box_shared_set_int(CHOSEN, by_user);
    apply();
    runtime_refresh();
}

void timekeeper_init(void)
{
    char text[48];
    on = box_shared_get_int(ON, true);
    box_shared_get_text(COUNTRY, country, sizeof(country), "");
    box_shared_get_text(PLACE, text, sizeof(text), "");
    char *comma = strchr(text, ',');
    if (comma) {
        *comma = '\0';
        zone = zone_find(text, comma + 1); // NULL if a new table has other places
    }
    lv_timer_create(on_check, CHECK_MS, NULL);
}

void timekeeper_take_utc(int64_t utc)
{
    // The answer has whole seconds, so it is half a second early on average
    utc_at_zero = utc * 1000000 + 500000 - esp_timer_get_time();
    apply();
}

void timekeeper_take_country(const char *code)
{
    if (strlen(code) != 2) {
        return;
    }
    if (strcmp(code, country) != 0) {
        strlcpy(country, code, sizeof(country));
        box_shared_set_text(COUNTRY, country);
    }
    bool fits = zone && strcmp(zone->country, country) == 0;
    if (!fits && (zone == NULL || !box_shared_get_int(CHOSEN, false))) {
        set_zone(zone_of_country(country), false); // none if the user has to say which
    }
}

bool timekeeper_is_on(void) { return on; }

void timekeeper_set_on(bool now)
{
    on = now;
    box_shared_set_int(ON, now);
    const zone_t *here = zone_of_country(country);
    if (now && here) { // on again: start afresh, whatever was chosen before
        set_zone(here, false);
    }
    apply();
}

bool timekeeper_is_automatic(void) { return on && zone && wifi_is_set_up() && box_clock_is_set(); }
const char *timekeeper_place(void) { return zone ? zone->place : "Choose"; }

const char *timekeeper_todo(void)
{
    return on && zone == NULL && utc_at_zero ? "Choose your time zone" : !box_clock_is_set() ? "Set the time" : "";
}

// ---- Choosing a zone ----

static lv_obj_t *first_page; // while it is open

static void on_first_deleted(lv_event_t *event) { first_page = NULL; }

static void leave_first(lv_timer_t *timer)
{
    if (first_page && lv_obj_get_screen(first_page) == lv_screen_active()) {
        ui_nav_pop();
    }
}

static void on_place(lv_event_t *event)
{
    set_zone(lv_event_get_user_data(event), true);
    if (first_page && lv_obj_get_screen(first_page) != lv_screen_active()) { // back over two pages, one after the other
        lv_timer_set_repeat_count(lv_timer_create(leave_first, UI_ANIM_MS + 80, NULL), 1);
    }
    ui_nav_pop();
}

// With the time there, which is the easiest way to see that it is the right one
static void add_place(lv_obj_t *group, const zone_t *item)
{
    int64_t utc;
    char text[8] = "";
    if (get_utc(&utc)) {
        time_t local = utc + zone_offset(item->rule, utc);
        struct tm fields;
        gmtime_r(&local, &fields);
        strftime(text, sizeof(text), "%H:%M", &fields);
    }
    ui_row(group, item->place, text, on_place, (void *)item);
}

static void on_region(lv_event_t *event)
{
    const char *region = lv_event_get_user_data(event);
    lv_obj_t *group = ui_group(ui_page_push(region), NULL);
    for (int i = 0; i < zone_count; i++) {
        if (strcmp(zones[i].region, region) == 0) {
            add_place(group, &zones[i]);
        }
    }
}

void timekeeper_choose(void)
{
    first_page = ui_page_push("Time zone");
    lv_obj_add_event_cb(first_page, on_first_deleted, LV_EVENT_DELETE, NULL);
    lv_obj_t *here = NULL;
    int64_t utc = 0;
    get_utc(&utc);
    for (int offset = 14 * 3600; offset >= -12 * 3600; offset -= 900) { // from east to west
        for (int i = 0; i < zone_count; i++) {
            if (strcmp(zones[i].country, country) == 0 && zone_offset(zones[i].rule, utc) == offset) {
                here = here ? here : ui_group(first_page, "In your country");
                add_place(here, &zones[i]);
            }
        }
    }
    lv_obj_t *regions = ui_group(first_page, here ? "Somewhere else" : "Where are you?");
    for (int i = 0; i < zone_count; i++) {
        if (i == 0 || strcmp(zones[i].region, zones[i - 1].region) != 0) {
            ui_row(regions, zones[i].region, "", on_region, (void *)zones[i].region);
        }
    }
}
