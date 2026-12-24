// Replaces the system itself (docs/adr/0051). There are two places in the flash: the new system is written into the
// one that is not running. After the restart it has to prove itself, or the bootloader goes back to the old one.
#pragma once

#include <stdbool.h>

// Call once, with the LVGL lock held, when the launcher is there.
void update_init(void);

// The system that was installed last and did not work, so this one is back. NULL if that is not what just happened.
const char *update_failed(void);

// Download a system in the background, check its signature, and restart into it. Call with the LVGL lock held.
void update_start(const char *url);
