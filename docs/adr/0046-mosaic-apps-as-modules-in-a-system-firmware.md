# ADR-0046 · mosaic: apps are modules inside a system firmware

- **Status:** Accepted; its store of modules replaced by [ADR-0050](0050-mosaic-apps-are-bui-packages.md)
- **Date:** 2026-12-23
- **Was:** ADR-0003 of the mosaic repository, before it moved here ([ADR-0047](0047-mosaic-lives-in-this-repository.md))

## Context
The owner wants an app store: apps are published on a server, people install them on the board, and they run there. In the long term mosaic should become something like an operating system. The first server is a Mac, later an S3 bucket.

Until now every app was a complete firmware of about 1 MB, of which Pomodoro's own code was 6 KB. The original partition layout had one place for an app. The owner does not need the original firmware and allowed a new layout.

## Decision
1. One system firmware in `mosaic/device/os/` contains the home screen, store, app manager, Wi-Fi, `ui`, `box` and LVGL.
2. Apps are ELF modules. The system loads them into PSRAM with Espressif's `elf_loader` and gives them a fixed list of functions.
3. One app runs at a time. Leaving it unloads it.
4. `BOX_API` numbers the interface between apps and system. The system refuses apps that do not fit.
5. The flash holds two 3 MB places for the system, so that it can update itself later, and 9.7 MB for files.
6. The store consists of static files only: a catalogue and packages.
7. Wi-Fi belongs to the system, with up to 6 saved networks. Apps and the store do not handle networks. Switching between them will be part of a settings module.

## Alternatives considered
| Option | Pros | Cons |
|---|---|---|
| Native modules loaded into PSRAM | 10-20 KB per app, opens in about 10 ms, full speed, existing C code still works | No protection from faulty or malicious apps; interface must stay compatible. **Chosen** |
| A complete firmware per app in its own partition | Independent of each other; official update mechanism | Room for a handful of apps, 1 MB downloads, a restart for every switch |
| WebAssembly or a script language | Apps can be isolated from the system | Slower, and every `ui`, `box` and LVGL function needs a binding |
| Keep the partition layout and store apps in `nvs` | `./dev restore` keeps working | Little room, shared with all settings |

## Consequences
**Easier**
- Apps build in seconds, need no project files and can be installed over USB or Wi-Fi.
- A fix in `ui` or `box` reaches all installed apps with one system update.

**Harder**
- Changing `ui.h`, `box.h` or LVGL can break installed apps, so `BOX_API` must be maintained.
- Apps cannot run in the background. Pomodoro pauses when the user leaves it.
- The original firmware can only be restored by rewriting the whole flash.

**Risks to watch**
- Apps have full access to the board, including saved Wi-Fi passwords. Packages must be signed, and the store must use HTTPS, before other people use it.
- A crash restarts the board. The home screen then says which app stopped.
- Memory that an app does not free stays occupied until the next restart.

**Follow-up:** signed packages, a settings module with Wi-Fi, updates of the system itself.
