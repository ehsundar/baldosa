# Native modules

Most apps are BUI screens and need no code: see [apps](apps.md). A module is an app in C, for what BUI cannot draw, such as a game. None of our apps is one any more ([ADR-0054](../../docs/adr/0054-named-actions-and-buttons-in-packages.md)). It can do anything the board can, so modules are not in the store: they are installed over USB.

A module has only its own code, about 10-20 KB plus 41 KB for its icon. The system in [`os/`](../device/os) contains everything else, such as LVGL, `ui` and `box`. It loads an app into PSRAM, connects it to those functions and calls its `app_main()`. The reasons are in [ADR-0046](../../docs/adr/0046-mosaic-apps-as-modules-in-a-system-firmware.md).

## An app's folder

| File | Contents |
| --- | --- |
| `app.json` | `name`, `summary` and `version`, a whole number that goes up with every release |
| `icon.svg` | The drawing of the icon, see [Icons](#icons) |
| `icon.png` | Made from it by `./dev icon`: 124 × 124 pixels in full colour |
| `main/*.c` | The code. C only, there is no build file |
| `test/*.c` | Optional tests that run on the Mac |

The folder's name is the app's id: a-z, 0-9 and `_`, at most 15 characters. It must never change, because updates and saved data depend on it.

```bash
./dev new my_app
```

```bash
rm apps/my_app/icon.svg && ./dev icon my_app timer '#FF453A'
```

```bash
./dev run my_app
```

`run` installs over USB. Icon names are on [phosphoricons.com](https://phosphoricons.com).

## Icons

Draw `icon.svg` with a `viewBox` of 124 × 124, then run `./dev icon my_app` to update `icon.png`. Icons of apps made of BUI screens are drawn the same way.

- Fill the whole square and leave the corners alone: the system rounds them.
- Use a vertical gradient as background, lighter at the top, and one large object of about 80 pixels in front of it with a soft shadow. The existing icons share the same shadow.
- Keep details at least 2 pixels wide. The home screen shows the icon at 104 pixels, the store at 72.

`./dev icon my_app <name> <colour>` creates a simple `icon.svg` with a white Phosphor symbol to start with.

## Life of an app

1. The system calls `app_main()`. It must call `ui_nav_root()` and return soon.
2. From then on, the app runs in LVGL callbacks and timers. One app runs at a time, and never in the background.
3. When the user swipes up from the bottom edge, all its screens are deleted. Save what should survive in `LV_EVENT_DELETE` of the root screen.
4. Its LVGL timers, KEY button functions and commands are removed, and then its code and variables are gone.

The app has to clean up the rest itself: memory from `malloc()`, and animations on anything but an LVGL object.

If an app crashes or hangs for 8 seconds, the board restarts, shows the home screen and says which app stopped.

## What apps can use

- everything in `ui.h` and `box.h`
- all public LVGL functions
- the C library and ESP-IDF functions in [`os/main/exports.txt`](../device/os/main/exports.txt)

The build fails with a list if an app uses anything else. FreeRTOS tasks, networking and files are not available yet. When an app needs one, add it to `box`.

`BOX_API` in `box.h` is the version of all this. Its comment explains when to change it. The system refuses apps that need a newer version or are too old.

## Package format

`<id>.app` consists of `MAPP`, the length of the JSON as a 32-bit little-endian number, the JSON, zeros up to a multiple of 4 bytes, and a stripped ELF file. The JSON holds `id`, `name`, `summary`, `version`, `api` and `icon`: 124 × 124 pixels in RGB565, little-endian, row by row, in Base64. Older packages have 64 × 64 opacities of a white picture instead, and a `color` behind it. The system still shows those.

## Looking up a crash

`./dev run` and `./dev logs` show a backtrace. For addresses inside the app, subtract the address from the log line `loader: <id> at 0x...` and add the address of `.text` in `apps/<id>/build/<id>.elf`. Then use `xtensa-esp32s3-elf-addr2line -e` with that file.
