// Replaces the system itself (docs/adr/0051). There are two places in the flash: the new system is written into the
// one that is not running. After the restart it has to prove itself, or the bootloader goes back to the old one.
#pragma once

#include <stdbool.h>

// Call once, with the LVGL lock held, when the launcher is there.
void update_init(void);

// The system that was installed last and did not work, so this one is back. NULL if that is not what just happened.
const char *update_failed(void);

// Is this start the first one of a new system, which has not proved itself yet?
bool update_is_on_trial(void);

// Is it downloading one, or on trial? Then the device should not be switched off.
bool update_is_busy(void);

// Look for a new version, and download it. From then on the next start is into it; the user is asked whether that should be
// now. Returns true if one is ready. A development build is left alone unless `asked`, which means that the user wants to know.
// Only for network jobs, connected and without the lock.
bool update_check(bool asked);

// The version that is ready, or an empty text.
const char *update_ready(void);

// Restart into it now.
void update_restart(void);

// For developers: download a system in the background, check its signature, and restart into it. Call with the LVGL lock held.
void update_start(const char *url);
