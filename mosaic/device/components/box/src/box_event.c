// Tells the app in front what happens to the device. Motion and noise report themselves; everything else is
// looked at once a second.
#include "box_private.h"

#include <stdatomic.h>

#define LOW_PERCENT 15
#define POSTED_MS   20

static box_event_cb_t handler;
static volatile bool online;
static atomic_uint posted; // one bit for each event

void box_event_set(box_event_cb_t on_event)
{
    handler = on_event;
}

void box_event_emit(box_event_t event)
{
    if (handler) {
        handler(event);
    }
}

void box_event_post(box_event_t event)
{
    atomic_fetch_or(&posted, 1u << event);
}

static void on_posted(lv_timer_t *timer)
{
    unsigned events = atomic_exchange(&posted, 0);
    for (int event = 0; events; event++, events >>= 1) {
        if (events & 1) {
            box_event_emit(event);
        }
    }
}

void box_set_online(bool now) { online = now; }
bool box_is_online(void) { return online; }

// Emit one of the two when a state has changed
static void watch(bool *before, bool now, box_event_t on, box_event_t off)
{
    if (*before != now) {
        *before = now;
        box_event_emit(now ? on : off);
    }
}

static void on_second(lv_timer_t *timer)
{
    static bool was_online, plugged_in, screen_on = true, low;
    bool external = box_power_is_external();
    box_battery_t battery = box_battery_read();
    watch(&was_online, online, BOX_EVENT_ONLINE, BOX_EVENT_OFFLINE);
    watch(&plugged_in, external, BOX_EVENT_PLUGGED_IN, BOX_EVENT_UNPLUGGED);
    watch(&screen_on, !box_screen_is_off(), BOX_EVENT_SCREEN_ON, BOX_EVENT_SCREEN_OFF);
    bool is_low = battery.present && !external && battery.percent <= LOW_PERCENT;
    if (is_low && !low) {
        box_event_emit(BOX_EVENT_BATTERY_LOW);
    }
    low = is_low;
}

void box_event_init(void)
{
    lv_timer_create(on_posted, POSTED_MS, NULL);
    lv_timer_create(on_second, 1000, NULL);
}
