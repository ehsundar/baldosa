// Switches the device off when nobody uses it and it runs on the battery. It asks first. See mosaic/docs/system.md.
#pragma once

// With the LVGL lock held, after listen_init() and system_init().
void power_init(void);
