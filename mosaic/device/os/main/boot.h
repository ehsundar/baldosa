// What the system does at every start (mosaic/docs/boot.md): the splash screen is on while everything local loads, and
// Wi-Fi is being joined behind it. Nobody waits for the network. Once it is there, in this order: the server learns that
// the device is up, apps are updated, a new version of the system is downloaded, notifications come in.
//
// What an app does when it opens is its own `boot`, in its package (runtime.c).
#pragma once

// Begin with the part that needs a network. Call once with the LVGL lock held, when the apps are loaded.
void boot_start(void);
