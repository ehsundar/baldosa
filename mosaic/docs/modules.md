# Native modules

A module is an app in C: games, and everything with logic of its own ([ADR-0056](../../docs/adr/0056-apps-with-logic-are-written-in-c.md)). Pages, forms and lists are BUI screens and need no code: see [apps](apps.md). A module can do anything the board can, so devices run only those [signed with our key](#package-format). They are in the [store](apps.md#8-versions-and-publishing) like other apps, or come over USB. What was installed over USB is left alone until it is got from the store.

A module has only its own code, about 10-20 KB plus 41 KB for its icon. The system in [`os/`](../device/os) contains everything else, such as LVGL, `ui` and `box`. It loads an app into PSRAM, connects it to those functions and calls its `app_main()`. The reasons are in [ADR-0046](../../docs/adr/0046-mosaic-apps-as-modules-in-a-system-firmware.md).

## An app's folder

| File | Contents |
| --- | --- |
| `app.json` | `name`, `summary` and `version`, a whole number that goes up with every release |
| `icon.svg` | The drawing of the icon, see [Icons](#icons) |
| `icon.png` | Made from it by `./dev icon`: 124 × 124 pixels in full colour |
| `main/*.c` | The code. C only, there is no build file |
| `screens` in `app.json` | Optional [screens in JSON](#screens-in-json) |
| `test/*.c` | Optional tests that run on the Mac |

The folder's name is the app's id: a-z, 0-9 and `_`, at most 15 characters. It must never change, because updates and saved data depend on it.

```bash
./dev new my_app
```

```bash
rm apps/my_app/icon.svg && ./dev icon my_app timer '#D4B26A'
```

```bash
./dev run my_app
```

`run` installs over USB. Icon names are on [phosphoricons.com](https://phosphoricons.com).

## Events and sensors

[`box.h`](../device/components/box/include/box.h) has everything, and [`apps/sensors`](../device/apps/sensors/main/main.c) uses most of it: a ball that rolls when the device is tilted.

```c
static void on_event(box_event_t event)
{
    if (event == BOX_EVENT_TURNED) {
        start(box_motion_turned()); // 1 counterclockwise, -1 clockwise, 2 half a turn
    } else if (event == BOX_EVENT_SHAKEN) {
        shuffle();
    }
}

void app_main(void)
{
    box_event_set(on_event);
    ui_nav_root(create_screen());
}
```

| Events | When |
| --- | --- |
| `TURNED`, `SHAKEN`, `FACE_DOWN`, `FACE_UP` | The device was moved. Turning also counts while it lies on a table, if it is quicker than 15 degrees a second |
| `LOUD` | A clap or a shout, while `box_microphone_listen(true)`. Nothing is recorded |
| `PLUGGED_IN`, `UNPLUGGED`, `BATTERY_LOW` | Within a second |
| `ONLINE`, `OFFLINE` | When a request succeeds or fails after the others did not. On the battery that is only every few minutes |
| `SCREEN_ON`, `SCREEN_OFF` | The app goes on running while the screen is off |

- **Tilting:** call `box_motion_read()` in every frame, and `box_screen_lock_turn(true)` at the start, or the picture turns in the middle of the game.
- **Buttons:** `box_key_is_down()` for `+` and `-` in a game, `box_key_set()` for single presses of `+`.
- **Other devices** may lack a sensor. Ask `box_has()` before a game depends on one.
- The handler runs in the LVGL task, so it may use `ui_*` and files, but not block.

Try events without moving the device: `./dev send "turn clockwise"`, `"tilt 12"`, or `"event 1"` with the number from `box_event_t`. `./dev send sensors` prints what they measure.

## Screens in JSON

Pages, forms and lists are quicker written as [BUI screens](apps.md#2-screens). Put them into `screens` of `app.json`, as in a package, and let the code do the rest. [Pomodoro](../device/apps/pomodoro) is made like that.

```json
"screens": { "/": { "title": "Counter", "body": [
    { "type": "text", "style": "title", "text": "{{count}}" },
    { "type": "button", "label": "Count", "action": { "type": "call", "action_id": "app.count" } } ] } }
```

```c
static void fill(box_values_t *values) { box_put_int(values, "count", count); }

static void on_action(const char *name, const box_values_t *params)
{
    if (strcmp(name, "count") == 0) {
        count++;
    }
}

void app_main(void)
{
    static const box_screens_t screens = {fill, on_action};
    box_screens_open(&screens);
}
```

- `fill` runs before every drawing: after an action, once a second, and after `box_screens_refresh()`. `clock`, `battery`, `app`, `account` and `route` are there already.
- `navigate`, `dismiss`, `keys`, `$if`, `$unless` and `$each` work as in packages. A form whose `submit` is an `app.*` action sends its values in `params` with every change.
- `system.*` actions work without a permission, except those that change the device. There are no `actions` or `boot`: that is what the code is for. Nothing checks the screens before they are on the device, and a value that `fill` does not put in is an empty text.
- A screen of its own goes on top with `ui_nav_push()`, as the game in [Battleship](sdk.md#battleship-as-an-example) does. An app without any JSON begins with `ui_nav_root()` instead.

## After the app is closed

An app never runs in the background. `box_alarm_add()` shows a card with a sound at a later time all the same. Save when things end, not how long they still take, and work out what has happened when the app opens: `catch_up()` in Pomodoro does that. A restart of the device forgets alarms.

## Servers

```c
static void on_answer(int status, const box_values_t *answer, void *user_data) { ... }

box_server_ask("/todos/api/v1/device/board?day=2026-12-24", NULL, on_answer, NULL);
```

The system joins Wi-Fi, signs the request as the device's owner and calls back, unless the app was closed. An app's server lets devices in only where it says so
([ADR-0059](../../docs/adr/0059-devices-in-other-apps.md)). Keep in a file what has to arrive, and give it an id, because an answer may get lost: [`sync.c`](../device/apps/finexito/main/sync.c) in Tasks does both.

## Public files and pictures

```c
box_public_ask("tiles/world.json", on_world, NULL);                 // JSON, answered as above
box_public_picture("tiles/i/<image>/256.webp", 116, on_picture, NULL); // 116 x 116 pixels in RGB565, to be freed
```

These read the platform's public bucket, as its web clients do ([ADR-0061](../../docs/adr/0061-modules-read-the-public-bucket.md)). They need no owner. The system scales
pictures while it decodes them, so ask for the size you show, and keep them yourself. Requests run one after the other: ask for what is on the screen first, and
have no more than two or three waiting. [`main.c`](../device/apps/tiles/main/main.c) of Baldosa, the wall of tiles, does that.

## Recording

`box_record_start()` and `box_record_stop()` make a WAV file in memory, a minute at most. Show that the device listens for as long as it does, as [`memo.c`](../device/apps/finexito/main/memo.c) does.

## Files

```c
box_file_save("save.bin", &game, sizeof(game));       // replaces the old one in one step
uint8_t *level = box_file_load("levels/3.bin", &size); // free() it
FILE *music = box_file_open("card/theme.raw", "rb");   // on the SD card, for more than fits in memory
```

Every app sees only its own folder. What is in the device is deleted with the app. On a card (FAT32) it is in `mosaic/<app>/` and stays, so a computer can put files there. Writing in the device takes about 5 ms per KB and stops drawing: save between levels.

## Icons

Draw `icon.svg` with a `viewBox` of 124 × 124, then run `./dev icon my_app` to update `icon.png`. Icons of apps made of BUI screens are drawn the same way.

- Fill the whole square and leave the corners alone: the system rounds them.
- One flat ground in a colour of the brand, one main shape and one or two small accents, on a grid of 3 × 3 tiles: [how to draw one](../../docs/baldosa-logo/guide/app-icons.png). No gradients, shadows or outlines, and no night (`#0B1310`) as the ground, because the screen is black.
- Keep details at least 3 pixels wide. The home screen shows the icon at 104 pixels, the store at 72.

`./dev icon my_app <name> <colour>` creates a simple `icon.svg` with a dark Phosphor symbol to start with, for example on gold, `'#D4B26A'`. The existing icons are copies from [`docs/baldosa-logo/icons/app/`](../../docs/baldosa-logo/README.md#icons).

## Life of an app

1. The system calls `app_main()`. It must call `ui_nav_root()` and return soon.
2. From then on, the app runs in LVGL callbacks and timers. One app runs at a time, and never in the background.
3. When the user swipes up from the bottom edge, all its screens are deleted. Save what should survive in `LV_EVENT_DELETE` of the root screen.
4. Its LVGL timers, KEY button functions and commands are removed, and then its code and variables are gone.

The app has to clean up the rest itself, in the function it gives to `box_close_set()`: memory from `malloc()`, and animations on anything but an LVGL object.

If an app crashes or hangs for 8 seconds, the board restarts, shows the home screen and says which app stopped.

## What apps can use

- everything in `ui.h` and `box.h`
- all public LVGL functions
- the C library and ESP-IDF functions in [`os/main/exports.txt`](../device/os/main/exports.txt)

The build fails with a list if an app uses anything else. FreeRTOS tasks and networking are not available yet. When an app needs one, add it to `box`.

`BOX_API` in `box.h` is the version of all this. Its comment explains when to change it. The system refuses apps that need a newer version or are too old.

## Package format

`<id>.app` consists of `MAPP`, the length of the JSON as a 32-bit little-endian number, the JSON, zeros up to a multiple of 4 bytes, a stripped ELF file, and 384 bytes of signature. That is RSA (PKCS #1 v1.5, SHA-256) over everything before it, made by `./dev build` with the [key of the system](system.md#updates-of-the-system); `signing-key.pub.der` is the public half in the firmware. The device checks it when it installs an app and whenever it opens one. The JSON holds `screens`, if there are any, and `id`, `name`, `summary`, `version`, `api` and `icon`: 124 × 124 pixels in RGB565, little-endian, row by row, in Base64. Older packages have 64 × 64 opacities of a white picture instead, and a `color` behind it. The system still shows those.

## Looking up a crash

`./dev run` and `./dev logs` show a backtrace. For addresses inside the app, subtract the address from the log line `loader: <id> at 0x...` and add the address of `.text` in `apps/<id>/build/<id>.elf`. Then use `xtensa-esp32s3-elf-addr2line -e` with that file.
