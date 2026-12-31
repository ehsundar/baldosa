# The SDK

**Summary.** There are two ways to write an app for mosaic, and they mix: screens in JSON, and logic in C. What the system offers to both is one list,
[`contracts/system.json`](../contracts/system.json). Decisions: [ADR-0050](../../docs/adr/0050-mosaic-apps-are-bui-packages.md), [ADR-0056](../../docs/adr/0056-apps-with-logic-are-written-in-c.md).

## Which one?

| | JSON only | C with JSON screens | C only |
|---|---|---|---|
| For | Pages, forms, lists, screens from a server | Games with menus, apps with rules | A single screen of its own |
| Example | [Counter](../apps/counter/app.json), [Timer](../apps/timer/app.json) | [Tasks](../device/apps/finexito), [Battleship](../device/apps/battleship), [Pomodoro](../device/apps/pomodoro) | [Baldosa](../device/apps/tiles), [Sensors](../device/apps/sensors), [Hello](../device/apps/hello) |
| Folder | `mosaic/apps/<id>` | `mosaic/device/apps/<id>` | `mosaic/device/apps/<id>` |
| Protection | Permissions, checked on the server and the device | None: it is trusted, so it has to be signed | The same |
| Reaches the device | Store, USB | Store, USB | Store, USB |
| Guide | [Apps](apps.md) | [Native modules](modules.md) | [Native modules](modules.md) |

## What the system offers

| | In JSON | In C (`box.h`) |
|---|---|---|
| Time | `clock.time`, `.date`, `.weekday`, `.set` | `box_clock_*` |
| Battery and cable | `battery.percent`, `.charging`, `.plugged_in` | `box_battery_read()`, `box_power_is_external()`; events |
| Network | `network.online`, `network.set_up`, `system.network.open` | `box_is_online()`; events |
| Owner | `account.paired`, `account.owner` | `box_owner()` |
| Buttons | `keys` of a screen | `box_key_set()`, `box_key_is_down()` |
| Sound | `system.sound.play`, `.notes` | `box_sound_play()`, `box_sound_notes()` |
| Screen | `system.screen.keep_on`, `.wake`, `.off` | `box_screen_*`; events |
| Motion | `motion.up`, `motion.face_down` | `box_motion_*`, 50 times a second; events |
| Listening | `listen.on`, `.recording`, live `.level`, `.lines`, `.open`, `system.listen.*` | None: use a screen in JSON |
| Microphone | `microphone.level` | `box_microphone_*`, `box_record_*`; events |
| Later | `system.timer.*` | `box_alarm_add()` |
| Servers | `server` of the package | `box_server_ask()`, `box_server_send()`: calls that an app has [for devices](../../docs/adr/0059-devices-in-other-apps.md) |
| Public files and pictures | Icons of apps only | `box_public_ask()`, `box_public_picture()`: the [public bucket](modules.md#public-files-and-pictures) |
| Saving | `data`, `system.data.*`, `system.history.add` | `box_store_*`, `box_file_*`, also on an SD card |
| Drawing | [BUI](apps.md#2-screens) | [`ui.h`](ui.md) and LVGL |
| Leaving | `system.app.close` | `box_app_close()`, `box_close_set()` |

What changes the device itself, such as Wi-Fi, installing apps, settings and pairing, is only for the system's own apps.

**Adding something.** Put it into `system.json` first, for JSON and for C, and then into `system.c` and `box.h`. A test fails while `box.h` and the contract differ:

```bash
cargo test -p mosaic --lib the_contract
```

## Battleship, as an example

| File | What it shows |
|---|---|
| [`app.json`](../device/apps/battleship/app.json) | Menu, results, help and settings in JSON. A shop would be one more screen |
| [`main.c`](../device/apps/battleship/main/main.c) | Everything between the game and the device: tilting, buttons, sound, saving, pausing |
| [`game.c`](../device/apps/battleship/main/game.c) | The rules, without any display code. [The test](../device/apps/battleship/test/test.c) plays 600 games and fails if it gets too easy or too hard |
| [`field.c`](../device/apps/battleship/main/field.c) | Drawing at about 50 pictures a second, by drawing only what has moved |
| [`art.c`](../device/apps/battleship/main/art.c) | Pictures that are calculated, so the app has 68 KB and no image files |

Rules that keep a game quick:

- Draw into one object with `LV_EVENT_DRAW_MAIN`, and call `lv_obj_invalidate_area()` for where a thing was and where it is. More than 32 areas at once make LVGL draw the whole screen.
- Multiply movement by the time since the last step. Pictures do not come evenly.
- Calculate large things in steps of about 10 ms from an LVGL timer, and say so on a JSON screen meanwhile.
- Free them in `box_close_set()`.

Play over USB: `./dev send "key plus" "tilt 12" "sleep 1" "key minus" "tilt 0"`.
