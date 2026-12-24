// Choosing a Wi-Fi network on the device (mosaic/docs/wifi.md). Joining the saved ones by itself is box_wifi.c. Passwords
// are entered on a page of the system, and no app sees them. Call with the LVGL lock held.
#pragma once

#include <stdbool.h>
#include "cJSON.h"

// Look for networks nearby, in the background.
void wifi_scan(void);

// Join a network that was found, after asking for its password if necessary. Returns NULL, or why it cannot be tried.
const char *wifi_join(const char *name);

// Has any network been saved?
bool wifi_is_set_up(void);

// `wifi` in placeholders. Free it.
cJSON *wifi_describe(void);
