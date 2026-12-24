// Notifications: a card at the top of the screen, with a sound. They belong to an app and open one of its screens. The
// server is asked for new ones now and then, and keeps them: here they are only shown. See mosaic/docs/notifications.md.
// Call with the LVGL lock held.
#pragma once

// Start asking the server. After runtime_start().
void notify_init(void);

// Ask it now.
void notify_check(void);

// Show one that the device made itself. `app` is "home" for the system. `sound` is "notice", "up", "down", "tick" or "none".
void notify_show(const char *app, const char *route, const char *title, const char *text, const char *sound);
