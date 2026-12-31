# System library: `components/box`

What every app on this board needs besides its UI. The functions for apps are in [`box.h`](../device/components/box/include/box.h), those for the system firmware in [`box_system.h`](../device/components/box/include/box_system.h).

| Service | Functions | Good to know |
| --- | --- | --- |
| Storage | `box_store_*` | Separate for every app, kept in the `nvs` partition |
| Sound | `box_sound_play()`, `box_sound_notes()` | Synthesised chimes and melodies, played in the background |
| Files | `box_file_*` | In the device (`/files/home/<app>`) and on the SD card (`mosaic/<app>`), see [modules](modules.md#files) |
| Events | `box_event_set()` | One handler for the app in front, see [modules](modules.md#events-and-sensors) |
| Motion | `box_motion_*` | Read 50 times a second. `motion.c` finds turns and shakes, tested by `./dev test box`. The panel turns the picture itself, so that costs no time |
| Microphone | `box_microphone_*` | Only how loud it is, and only while an app listens. The system itself can hear more: [listening](#listening) |
| Clock | `box_clock_*` | Local time from the RTC chip. Lost without power, so check `box_clock_is_set()` |
| Screen | `box_screen_*` | Dims after 30 s and switches off after 2 min; with **Always on** in the settings, or while an app asks for it, it only dims. The touch that wakes it presses nothing |
| Buttons | `box_key_set()`, `box_keys_set()` | Modules get click and long press of `+`; the rest is the system's. A press while the screen is off only switches it on |
| Battery | `box_battery_read()` | Also disables the temperature measurement that disturbs charging |
| Settings | `box_settings_add()` | Rows for all of the above, saved once for all apps |
| Console | `box_console_add()` | Your own commands for `./dev send` |
| Wi-Fi | `box_wifi_*` | System only. Up to 6 networks; joins the strongest. On only while something is loading, and 15 s longer; with power from USB it stays on for [notifications](notifications.md) |
| Home gesture | `box_home_*` | System only. Swipe up from the bottom edge |

A minimal app:

```c
#include "box.h"

void app_main(void)
{
    ui_nav_root(create_screen());
}
```

See [modules.md](modules.md) for everything around it. Apps made of BUI screens reach some of this through `system.*` actions: [apps.md](apps.md#4-what-the-system-offers).


## Listening

[`listen.c`](../device/os/main/listen.c) is a service of the system, for apps with the permission `listen` ([Apps §4](apps.md#4-what-the-system-offers)).

- **Hearing:** `box_microphone_hear()` gives it every 50 ms as µ-law, also while no app uses the microphone.
- **Silence stays here:** [`pieces.c`](../device/os/main/pieces.c) knows how quiet the room is, starts half a second before anything 8 dB louder, and ends after 2 seconds of silence.
- **The level** (`listen.level`) is measured from that quiet, not on the scale of `microphone.level`, where speech across a desk hardly moves.
- **Pieces of a second** go to Scribe one after the other, as jobs of `net.c`. They stay in PSRAM until the server has written down their words: up to two minutes, fewer if memory is short.
  After that the oldest are lost.
- **From start to stop is a session,** which [Scribe](../../scribe/docs/scribe.md#4-sessions) keeps as one. After the last piece the device says that it is over, for half an hour if it has to; then the
  server notices by itself. Starting again before that goes on with the same session; starting in the other way, with or without the sound, has to wait for it.
- **With the sound** (`"record": true`) the server keeps what it gets, and the red dot is wide. It is chosen at every start.
- **Another owner, or none,** ends it, and everything of the last one goes: the words on the screen and the sound that waits.
- **The screen** goes dim instead of off, so that the red dot is seen, unless somebody switches it off with the button.
- **An update** does not ask for a restart while it listens.

`./dev send "listen on"`, `"listen record"`, `"listen off"` and `"listen"` start it without and with the sound, stop it, and say how many pieces wait and how quiet it is.

## Switching off

[`power.c`](../device/os/main/power.c) saves the battery when nobody uses the device. After 10 minutes without a touch, a button or a notification it lights the screen, beeps and asks **Stay on?**
Any touch, button, notification or cable is a yes, and the question goes. Without an answer within a minute it goes to the home screen, so that apps save, and switches off. The middle button starts it again.

It does not ask while it has something to do: a timer or an alarm, listening, words that Scribe still has to get (for up to half an hour), a recording, an update that is downloading or has to prove itself, or an app that keeps the screen on. Nor with a cable, without a battery, or with **Always on**; the 10 minutes begin when that ends.
That setting is off until somebody switches it on. A card on the screen does not keep it on: those from the server come again, the end of a timer does not. When to ask is decided in [`idle.c`](../device/os/main/idle.c), checked by `./dev test os`.

`./dev send "idle 5"` asks after 5 seconds, also with a cable; `"idle"` goes back to normal.

The home screen shows roughly how full the battery is, next to the time: green while it charges, red at 15% or less.

## Operating the board from the Mac

The system and all apps can be controlled over USB, without restarting it:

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
| `key [plus\|minus\|power] [long]` | Press a button on the case, `plus` if none is named |
| `notify APP ROUTE TITLE` | Show a notification ([notifications](notifications.md)). `notify` alone asks the server for new ones now |
| `turn [clockwise]` | As if the device had been turned by a quarter, counterclockwise if nothing else is said |
| `tilt DEGREES` | As if the device were tilted to the right, or to the left with a negative number, until `tilt 0` |
| `event NUMBER` | Send an event of `box_event_t` to the app |
| `sensors` | What the motion sensor and the microphone measure |
| `shot FILE.png` | Save exactly what is sent to the panel |
| `time` | Set the clock to the Mac's local time (also `./dev time`) |
| `info` | Free memory, current brightness and unused stack of the tasks that draw |
| `screen FILE.json` | Show a BUI document, see [platform.md](platform.md). Its actions are printed |
| `forget` | Delete everything the running app has stored. Open it again afterwards |
| `apps` | List installed apps |
| `open ID`, `home` | Open an app, or leave it |
| `sync` | Look for new versions and installs now, as at the start ([apps](apps.md#6-the-bucket-and-updates)) |
| `update [URL]` | Without an address the same as **Check for updates**. With one: download that system, check its signature and restart into it ([updates](#updates-of-the-system)) |
| `platform [ADDRESS]` | Show or change the Baldosa server of the device: its account, store and apps |
| `sleep SECONDS` | Wait before the next command |

Run several commands in one `send`: connecting takes a few seconds. Screenshots do not show brightness, real panel colours or how smooth animations are.

Modules can add their own with `box_console_add()`.

## Saved Wi-Fi networks

`./dev run os` copies the networks in `wifi.local.json` to the board. Git ignores that file, and the board has room for 6 networks:

```json
[
    {"name": "Home", "password": "secret"}
]
```

`./dev wifi add` saves one without a file. Everyone else does it [on the device](wifi.md).

## The splash screen

While the board starts, [`splash.c`](../device/os/main/splash.c) lets a wall of tiles come alive within one second: tiles pop up, two rows slide past each other, a gold tile grows and pushes its neighbours away, and the name rises letter by letter. There are no pictures in it: the tiles are rounded rectangles, and [`wordmark.c`](../device/os/main/wordmark.c) draws the name from 2 KB of curves made by `board/wordmark.sh`.

- The clock decides where everything is, so slow drawing gives fewer pictures, never a longer animation. The log says how many there were: about 36.
- Only the parts in `changes` are redrawn. After changing a movement, check that its part is still large enough and its time long enough, or traces stay behind.
- Reading the flash stops all drawing. `main.c` therefore loads the apps in a task of its own while the display powers up, before the splash screen.
- The launcher waits for the end of the animation. If the start ever takes longer, a quiet loop of 1.6 s follows.
- The screen deletes itself, with its memory, as soon as the launcher is loaded.

## Updates of the system

[`update.c`](../device/os/main/update.c) replaces the system over the internet ([ADR-0051](../../docs/adr/0051-mosaic-firmware-updates.md)). The device looks at
`latest.json` at every [start](boot.md), once a day, and with **Settings, Apps, Check for updates**.

1. A higher version is downloaded in the background, not while the battery is under 30% without a cable. Then the device asks: **Restart**, or **Later**, which means its next start. Settings, Device has **Restart to update** until then.
   It does not ask over a dialog, while a timer runs, or while nobody is there.
2. The download goes straight into the place that is not running. Nothing changes until it is complete and its signature fits the running system's.
3. After the restart, the new system is on trial. It is accepted after a minute if the bucket answers, or if no saved network is in range; otherwise it is asked again every minute.
4. Any restart before that, a crash or a pulled cable too, brings the old system back, and the launcher says so. A version that has failed twice is only tried again with **Check for updates**.
5. A development build (`-dev`) is never replaced by itself, only with **Check for updates**.

- `./dev logs` restarts the board, so using it within that minute undoes an update. `./dev send "logs 10"` does not.
- **The key** that signs the system is `~/.config/mosaic/signing-key.pem` (`MOSAIC_SIGNING_KEY` for another path). A device only accepts updates
  signed with the key of the system it runs, so losing it means flashing every device over USB. `./dev key` made it; keep a copy elsewhere. GitHub has it as a secret for releases, which cannot be read back. `signing-key.sha256` is the fingerprint
  of its public half, and builds with another key stop.
- **The version** is the number of commits that touched `os`, `components` or `board`. Builds of `./dev` end in `-dev`; `./dev build os release` leaves that out and wants everything committed ([releases](firmware.md#2-release-a-version)).
- A system flashed over USB is not on trial.

## Adding a service

Add it here if a second app could use it. Prefix it with `box_`, make its callbacks run in the LVGL task, and never block there: slow work belongs in its own task, as in [`box_sound.c`](../device/components/box/src/box_sound.c).

## Gotchas

- `bsp_display_lock()` returns false on success, because the board package converts `ESP_OK` to a bool. `box_lock()` hides this.
- Never erase the `nvs` partition when it fails to open, as ESP-IDF examples do. It holds the data of all apps and the saved networks.
- Reading JSON takes stack for every level. `CONFIG_CJSON_NESTING_LIMIT` is 64 for that reason, and the server allows 32 in packages.
- Internal RAM is tight while Wi-Fi is on. Without a piece of 8 KB, parts of the picture stay missing and the log says `Draw bitmap failed`. `info` shows the largest piece. LVGL has all of its memory in PSRAM (`box_memory.c`), so a long page costs no internal RAM. Large buffers and the stacks of tasks that never write to flash belong in PSRAM. `box_display.c` therefore limits how much is sent to the display at once.
- LVGL ignores touches while a page slides in, so a swipe during those 0.2 s does nothing.
- Drawing a deeply nested screen takes a lot of stack. LVGL's task and the console have 16 KB for that reason; with 8 KB, BUI screens crashed the board now and then. Check `info` after building something nested.
- LVGL draws in software. Code in the sound or console task must leave the CPU time to do so.

## Flash layout

Defined in [`board/partitions.csv`](../device/board/partitions.csv).

| Partition | Size | Contents |
| --- | --- | --- |
| `nvs` | 256 KB | Settings, data of all apps and saved Wi-Fi networks, unencrypted |
| `ota_0`, `ota_1` | 3 MB each | The system. An [update](#updates-of-the-system) goes into the one that is not running |
| `files` | 9.7 MB | LittleFS: downloaded packages with their ETags in `/files/packages`, what packages save in `/files/data`, files of modules in `/files/home`, modules in `/files/apps` |
