# ADR-0056 · On mosaic, logic and games are written in C; JSON draws screens

- **Status:** Accepted (the owner's direction). Step 1 and the local half of step 2 are built; the rest is planned and still open where it says so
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

### Steps

| Step | State |
|---|---|
| 1. Events, motion, microphone, melodies, buttons, turning | Built |
| 2. Files in the device and on the SD card | Built; the card has not been tried |
| 3. Files that follow the person to other devices, such as progress in a game | Planned |
| 4. The server sends files and events to an app | Planned |
| 5. A C app shows JSON screens, whose buttons call its functions; Pomodoro becomes the first | Planned |
| 6. The store carries C apps, over Wi-Fi and from the SD card | Planned |

### Open

- **Sync (3):** what wins when two devices have both changed a file. Proposed: a folder `sync/` with small files, belonging to the person and not the device; the newest wins
  unless the app offers a function that joins two versions.
- **The store (6):** C code can do anything the board can, also read the Wi-Fi passwords. Proposed: devices run only C apps signed with a key of ours, whether they come from the store
  or from a card. Other people's apps stay packages. Installing over USB stays possible for developers.
- **Compatibility (6):** a store has to carry a build for each `BOX_API_OLDEST` that is still in use.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Event handlers and a lookup table in packages | Changes without code; the server checks every action | A programming language in JSON, step by step, and still no games |
| WebAssembly or a script language | Isolated from the system | Slower, and a binding for every function of `ui`, `box` and LVGL |
| Everything in C | One way to do it | Pages, forms and the store would need a new build for every change of a text |

## Consequences

- Easier: a game has everything the board offers, at full speed, and is built in seconds.
- Harder: `BOX_API` now has far more in it that must not break. It is 7.
- Watch out: internal RAM. Pieces from 2 KB on go to PSRAM now; with the usual 16 KB, drawing failed while the network was busy.
- Watch out: turning a device that lies flat is noticed by its gyroscope alone. Carried flat around a corner, the picture turns too, until the device is tilted.
