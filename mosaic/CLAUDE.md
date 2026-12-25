# mosaic

The Baldosa platform on a device: a small operating system with an app store, and its apps, for the Waveshare ESP32-S3-Touch-AMOLED-2.16, a boxed ESP32-S3 with a 480 × 480 touchscreen. Written in C or C++ with ESP-IDF 6.1.1 and LVGL 9. How it joins the platform (BUI, sign-in) is in `docs/platform.md`.

The rules of the repository's root `CLAUDE.md` apply here too, including Git: commit to `main`, push only when the owner asks. The repository is public: never commit Wi-Fi credentials, API keys, flash dumps or anything from `device/backup/`.

## Layout

Paths below, and in the comments of the code, are relative to `device/` unless they start with `docs/`, which is `mosaic/docs/`.

| Path | Contents |
| --- | --- |
| `../apps/<name>/` | Apps made of BUI screens, one `app.json` each, the launcher, settings and store too. **Read `docs/apps.md`** |
| `../contracts/` | What the system offers to apps (`system.json`) and how placeholders work (`template.json`): the server and the firmware are held to both |
| `os/` | The system firmware, the only ESP-IDF project: `boot.c` is what every start does, `runtime.c` runs apps, `system.c` is what they can use, `notify.c` shows notifications, `packages.c` and `sync.c` keep them, `loader.c` runs modules, `update.c` replaces the system itself |
| `apps/<name>/` | Native modules: games, and apps with logic. **Read `docs/modules.md`**. `apps/hello` is the starter that `./dev new` copies |
| `board/` | Hardware settings (`sdkconfig.defaults`), partition layout and the tools behind `./dev` |
| `components/ui/` | Apple-style UI kit (`ui_*`): colours, fonts, icons, navigation, controls, lists. **Read `docs/ui.md` before building UI** |
| `components/box/` | System library (`box_*`): storage, files, events, motion, microphone, sound, clock, screen dimming, KEY button, battery, shared settings, console. `box.h` is for apps, `box_system.h` (Wi-Fi and more) only for `os/`. **Read `docs/system.md`** |
| `components/bui/` | Draws the platform's BUI documents with the UI kit. System only. Held to `bui/contracts/bui-fixtures/` |
| `components/webp/` | The decoder of libwebp, copied unchanged. System only |
| `docs/sdk.md` | Writing apps: JSON or C, and what the system offers to both. **Start here for a new app** |
| `docs/platform.md` | mosaic as a client of the platform: BUI on the device, sign-in, what is built |
| `docs/hardware.md` | Pins, I2C addresses and peripheral quirks. **Read before touching hardware** |
| `docs/ui.md`, `docs/system.md` | Design rules and guides for the two shared components |
| `docs/development.md` | Toolchain setup, examples and troubleshooting |
| `firmware/factory/` | The original Waveshare app. Do not modify |
| `backup/` | Private full dump of the board, git-ignored. Never delete or commit |

The server (`mosaic/server`, crate `mosaic`) and the website (`mosaic/web`) follow the root `CLAUDE.md` and `kit/docs/app-template.md`; their design is `docs/pairing.md`, `docs/apps.md` and `docs/firmware.md`.

Decisions about mosaic are ADRs in the repository's `docs/adr/`, from ADR-0045.

## Commands

Run them in `mosaic/device/`, or as `just device <command>` from the repository root.

```bash
./dev run <app>             # an app of mosaic/apps: install over USB, open. Check it: just run mosaic check mosaic/apps/<app>
./dev new <app>             # create a native module from the starter; the next three are for modules too
./dev build <app>           # compile into a package
./dev run <app> [seconds]   # compile, install over USB, open, then show logs (default 10 s)
./dev test <app>            # run the app's tests on this Mac; also: test os, bui, box
./dev icon <app>            # make icon.png from icon.svg, see docs/modules.md
./dev build os              # compile the system; also: run os, clean os
./dev build os release      # the same with a version for devices; everything must be committed
./dev wifi                  # list saved networks; also: wifi add, wifi remove <name>
./dev logs [seconds]        # restart the board and show logs
./dev shot [file.png]       # save what is on the screen
./dev send <command>...     # tap, swipe and more, see docs/system.md
./dev screen <file.json>    # show a BUI document
./dev fixtures              # open every shared BUI fixture on the board, after changing bui or ui
./dev time                  # set the board's clock from this Mac
```

`./dev` activates ESP-IDF itself. For any other `idf.py` command, run `. ~/esp/activate.sh` first.

`./dev wifi add`, `./dev monitor os` and `./dev menuconfig os` need an interactive terminal, so they are for the user. Claude should use `run` and `logs`, which exit by themselves: 0 = fine, 1 = crash, 2 = no output.

## Workflow

1. Check `docs/hardware.md` for the pins and quirks involved.
2. Build the system once with `./dev build os`. That takes a minute or more; apps build in seconds.
3. Run `./dev run <app>`, or `./dev run os` for the system, and read the log for errors.
4. Check the screens yourself: operate the app with `./dev send` and look at the result of `./dev shot`. Put several commands in one `send`, because connecting is slow.
5. Ask the user to confirm what that cannot show: sound, real touch, smoothness of animations, brightness and colours on the panel. Do not claim those work before they do.
6. Commit.

## Rules for apps made of BUI screens

- For pages, forms and lists. Games and apps with logic are modules in C, and packages get no more ways to express logic (ADR-0056).
- What the buttons on the case do is `keys` of a screen, and what follows from something else is `actions` of the package: `docs/apps.md` §2. What it does when it opens is `boot`: `docs/boot.md`.
- Raise `version` in `app.json` with every change that is released, for apps in C too: a release uploads new versions, and an admin publishes them (`docs/apps.md` §8).
- BUI gets no hardware. A new ability of the device is a value, a service or a sheet in `system.c`, behind a permission: `docs/apps.md` §4.
- `system.json` also lists everything in `box.h`: change both together, and `docs/sdk.md` (ADR-0056).
- Changing `system.json` or the placeholder rules means changing both sides. `./dev test os` and `cargo test -p mosaic` run the shared cases.

## Shared components first

- Build every module on `ui` and `box`. Look in `ui.h` and `box.h` before writing any UI or system code, and do not style raw LVGL widgets in an app.
- If something is missing and another app could use it, add it to the shared component rather than to the app, then document it in the header and in `docs/ui.md` or `docs/system.md`. Do not add options nobody uses yet.
- Follow the Apple-style design rules in `docs/ui.md`, and use only the colours, fonts and spacing defined in `ui.h`.
- `ui` must stay free of hardware code. `box` may use `ui`, never the other way round.
- Shared components are part of the system: after changing one, run `./dev run os`. After changing `ui.h`, `box.h`, `os/main/exports.txt` or LVGL, follow the comment at `BOX_API` in `box.h`, because installed apps depend on them.
- Keep an app's rules and calculations in plain C files without LVGL or ESP-IDF, so `./dev test` can check them.

## Rules for module code

- `app_main()` runs in the LVGL task, like every callback. Call `ui_nav_root()` or, for screens in JSON, `box_screens_open()`, and return; never block.
- Save what should survive in `LV_EVENT_DELETE` of the root screen. Free your own `malloc()` memory.
- Modules can only use what the system exports, see `docs/modules.md`.

## Rules for system code

- For hardware, use the board package `waveshare/esp32_s3_touch_amoled_2_16` (`bsp_*` functions). Do not write drivers for what it already covers.
- LVGL runs in its own task. Wrap `ui_*`, `box_*` and LVGL calls from other tasks, including `app_main()` in `os/`, in `box_lock()` and `box_unlock()`. LVGL event callbacks already hold the lock.
- Never block in an LVGL callback. Put slow work in a FreeRTOS task.
- I2C is shared: get the bus from `bsp_i2c_get_handle()`, do not create a second one.
- Put large buffers in PSRAM with `heap_caps_malloc(size, MALLOC_CAP_SPIRAM)`; internal RAM is scarce.
- The partition layout is `board/partitions.csv`. Changing it erases installed apps and settings on every board.
- The system is signed with a key outside the repository (`docs/system.md`). The same key signs modules. Never copy it into the repository, print it or replace it: devices accept no other.
- `wifi.local.json` holds the owner's Wi-Fi networks for `./dev run os`. It is git-ignored: never commit it or print its passwords.
- Requests are jobs of `net.c`, never an HTTP client of your own.
- Wi-Fi belongs to the system. Neither apps nor the store handle networks or passwords.
- Settings go in `board/sdkconfig.defaults`. Run `./dev clean os` after changing it. Never edit or commit the generated `sdkconfig`.
- Add libraries in `os/main/idf_component.yml` and commit the resulting `dependencies.lock`.
