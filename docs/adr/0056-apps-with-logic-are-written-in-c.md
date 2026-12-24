# ADR-0056 · On mosaic, logic and games are written in C; JSON draws screens

- **Status:** Accepted (the owner's direction). Steps 1, 2 and 5 are built, the others planned
- **Date:** 2026-12-24
- **Builds on:** [ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md), [ADR-0050](0050-mosaic-apps-are-bui-packages.md), [ADR-0051](0051-mosaic-firmware-updates.md)
- **Amends:** ADR-0050 and [ADR-0054](0054-named-actions-and-buttons-in-packages.md): packages get no more ways to express logic, and modules are no longer only a developer's tool

## Context

Apps should react to the device being turned or shaken, to noise, and to losing the network. The owner also wants to write games for it. Packages could
have had event handlers in JSON, next to their named actions, but every step in that direction makes JSON more of a programming language, and a game could never be
written in it. The module loader of ADR-0046 already runs C at full speed: 10-20 KB for an app, opened in about 20 ms.

## Decision

1. **Logic is C, screens are JSON.** Packages stay for what they are good at: pages, forms, the store, sign-in. What they can do today keeps working, but `actions` get no
   events, no conditions beyond those there are, and no transformations.
2. **Apps reach the device through `box.h`**: events with one handler for the app, motion, how loud it is, melodies, buttons, files. A device without a sensor says so (`box_has()`).
3. **An event carries no data.** It says that something happened; functions such as `box_motion_turned()` say what the situation is.
4. **The picture turns with the device**, for every app. A game that is steered by tilting stops it. Users can switch it off.
5. **One set of file functions** for the device and the SD card. Every app sees only its own folder; a name that starts with `card/` is on the card.
6. **Devices run only C apps that we have signed**, wherever they come from: the store, a card or USB. C code can do anything the board can, also read the Wi-Fi passwords. The
   key is the one that signs the system (ADR-0051), so there is one to keep safe. Its public half is in the firmware, and the signature is checked at every opening. Other people's apps stay packages.
7. **A C app may have its screens in JSON**, as in a package. The app fills in the values, and an action `app.<name>` calls it. Such screens may use every `system.*` action but those that change the device.
8. **One contract for both.** `contracts/system.json` lists what the system offers in JSON and in C, and a test holds `box.h` to it. A new ability goes into both, unless it makes no sense in one.
9. **An app does not run in the background.** What has to happen after it was closed is an alarm (`box_alarm_add()`), and it works out the rest when it opens again.
10. **When two devices have changed the same file, the newest one wins** (the owner's decision, for step 3).

### Steps

| Step | State |
|---|---|
| 1. Events, motion, microphone, melodies, buttons, turning | Built |
| 2. Files in the device and on the SD card | Built; the card has not been tried |
| 3. Files that follow the person to other devices, such as progress in a game | Planned |
| 4. The server sends files and events to an app | Planned |
| 5. A C app shows JSON screens, whose buttons call its functions; Pomodoro is the first | Built |
| 6. The store carries C apps, over Wi-Fi and from the SD card | Over Wi-Fi: built ([ADR-0060](0060-mosaic-app-versions-published-by-an-admin.md)). SD card: planned |

### Open

- **Sync (3):** which files follow the person. Proposed: small ones in a folder `sync/`, belonging to the person and not the device.
- **Pomodoro in the store (6):** until C apps are there, the store keeps offering the last version made of JSON (7).
- **Compatibility (6):** a store has to carry a build for each `BOX_API_OLDEST` that is still in use.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Event handlers and a lookup table in packages | Changes without code; the server checks every action | A programming language in JSON, step by step, and still no games |
| WebAssembly or a script language | Isolated from the system | Slower, and a binding for every function of `ui`, `box` and LVGL |
| Everything in C | One way to do it | Pages, forms and the store would need a new build for every change of a text |

## Consequences

- Easier: turning the device starts Pomodoro, and its rules are tested on a computer.
- Harder: without the signing key nobody can try a C app on a device, not even their own. Another device needs a firmware with another key.
- Watch out: alarms are lost when the device restarts. Pomodoro sets them again when it is opened.
- Easier: a game has everything the board offers, at full speed, and is built in seconds.
- Harder: `BOX_API` now has far more in it that must not break. It is 7.
- Watch out: internal RAM. Pieces from 2 KB on go to PSRAM now; with the usual 16 KB, drawing failed while the network was busy.
- Watch out: turning a device that lies flat is noticed by its gyroscope alone. Carried flat around a corner, the picture turns too, until the device is tilted.
