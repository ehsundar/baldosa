# Apps, packages and the store

An app is a small module with only its own code, about 10-20 KB plus 41 KB for its icon. The system in [`os/`](../device/os) contains everything else, such as LVGL, `ui` and `box`. It loads an app into PSRAM, connects it to those functions and calls its `app_main()`. The reasons are in [ADR-0046](../../docs/adr/0046-mosaic-apps-as-modules-in-a-system-firmware.md).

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

`run` installs over USB, so it needs neither Wi-Fi nor the store. Icon names are on [phosphoricons.com](https://phosphoricons.com).

## Icons

Draw `icon.svg` with a `viewBox` of 124 × 124, then run `./dev icon my_app` to update `icon.png`. The system's own icons are in `os/main/icons`; `./dev icon os` updates those.

- Fill the whole square and leave the corners alone: the system rounds them.
- Use a vertical gradient as background, lighter at the top, and one large object of about 80 pixels in front of it with a soft shadow. The existing icons share the same shadow.
- Keep details at least 2 pixels wide. The home screen shows the icon at 104 pixels, the store at 72.

`./dev icon my_app <name> <colour>` creates a simple `icon.svg` with a white Phosphor symbol to start with.

## Life of an app

1. The system calls `app_main()`. It must call `ui_nav_root()` and return soon.
2. From then on, the app runs in LVGL callbacks and timers. One app runs at a time, and never in the background.
3. When the user swipes up from the bottom edge, all its screens are deleted. Save what should survive in `LV_EVENT_DELETE` of the root screen, as Pomodoro does.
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

## The store

The store is a folder of plain files: `catalog.json` and the packages. The catalogue lists the same JSON for every app, plus `file`, `size` and `sha256`. Any web server can offer it, including an S3 bucket. The board loads at most 1 MB, which is enough for about 24 apps because every entry includes its icon.

```bash
./dev publish pomodoro
```

```bash
./dev serve
```

`publish` writes to `store/`, which git ignores. `serve` offers that folder in the local network on port 8080 and saves its address on the board. The Mac's address can change, so run it again if the store cannot be reached.

To move to S3, upload the contents of `store/`, make them readable and set the address:

```bash
./dev send "store https://example-bucket.s3.eu-central-1.amazonaws.com"
```

**Before offering it to other people**, packages need signatures. An app can do anything the board can, and the checksum only detects damaged downloads, not a manipulated store.

## Looking up a crash

`./dev run` and `./dev logs` show a backtrace. For addresses inside the app, subtract the address from the log line `loader: <id> at 0x...` and add the address of `.text` in `apps/<id>/build/<id>.elf`. Then use `xtensa-esp32s3-elf-addr2line -e` with that file.
