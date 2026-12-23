# System library: `components/box`

What every app on this board needs besides its UI. The functions are listed and explained in [`box.h`](../components/box/include/box.h).

| Service | Functions | Good to know |
| --- | --- | --- |
| Start-up | `box_start()` | Starts the display, UI kit and all services |
| Storage | `box_store_*` | Separate for every app, kept in the `nvs` partition |
| Sound | `box_sound_play()` | Synthesised chimes, played in the background |
| Clock | `box_clock_*` | Local time from the RTC chip. Lost without power, so check `box_clock_is_set()` |
| Screen | `box_screen_*` | Dims after 30 s and switches off after 2 min. The touch that wakes it presses nothing |
| KEY button | `box_key_set()` | Click and long press |
| Battery | `box_battery_read()` | Also disables the temperature measurement that disturbs charging |
| Settings | `box_settings_add()` | Rows for all of the above, saved once for all apps |
| Console | `box_console_add()` | Your own commands for `./dev send` |

A minimal app:

```c
#include "box.h"

void app_main(void)
{
    box_start();
    box_lock();
    ui_nav_root(create_screen());
    box_unlock();
}
```

`main/CMakeLists.txt` needs nothing extra: apps see all components by default.

## Operating the board from the Mac

Every app built on `box` can be controlled over USB, without restarting it:

```bash
./dev shot screen.png
```

```bash
./dev send "tap 240 240" "sleep 1" "shot after.png" info
```

| Command | Effect |
| --- | --- |
| `tap X Y` | Touch the screen |
| `drag X1 Y1 X2 Y2 [MS]` | Swipe or scroll |
| `key`, `key long` | Press the KEY button |
| `shot FILE.png` | Save exactly what is sent to the panel |
| `time` | Set the clock to the Mac's local time (also `./dev time`) |
| `info` | Free memory and current brightness |
| `forget` | Delete everything this app has stored. Restart afterwards |
| `sleep SECONDS` | Wait before the next command |

Run several commands in one `send`: connecting takes a few seconds. Screenshots do not show brightness, real panel colours or how smooth animations are.

Apps can add their own, for example `ff SECONDS` and `state` in the Pomodoro app.

## Adding a service

Add it here if a second app could use it. Prefix it with `box_`, make its callbacks run in the LVGL task, and never block there: slow work belongs in its own task, as in [`box_sound.c`](../components/box/src/box_sound.c).

## Gotchas

- `bsp_display_lock()` returns false on success, because the board package converts `ESP_OK` to a bool. `box_lock()` hides this.
- Never erase the `nvs` partition when it fails to open, as ESP-IDF examples do. The original Waveshare app keeps its settings there.
- LVGL draws in software. Code in the sound or console task must leave the CPU time to do so.
