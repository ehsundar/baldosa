# ADR-0054 · mosaic's packages get named actions and the buttons on the case; Pomodoro becomes one

- **Status:** Accepted (the owner's direction; the details are this ADR's); amended by [ADR-0056](0056-apps-with-logic-are-written-in-c.md): packages get no more logic
- **Date:** 2026-12-24
- **Builds on:** [ADR-0008](0008-own-sdui-protocol.md), [ADR-0050](0050-mosaic-apps-are-bui-packages.md)
- **Amends:** [ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md) and ADR-0050: no app of ours is a native module any more

## Context

The owner wants every app to be JSON. A new device shows only Settings and the store; everything else is installed and can be deleted.
Pomodoro was still C code, because one thing has to follow from another there: when a focus session ends, it is counted and a break may
begin, also while the app is closed. The case has three buttons, `+`, `-` and power between them, and packages should decide what they do.

## Decision

1. **A package may have `actions`:** named lists of ordinary BUI actions with placeholders and conditions. `app.<name>` runs one. Each step
   sees what the steps before it changed. A list may run another, four deep at most.
2. **A timer names what happens at its end** (`done`), and the device runs that whether the app is open or not. Every app has a timer of its own.
3. **There are still no expressions.** What an app needed them for is a service: `wrap` in `system.data.add`, `system.data.toggle`, and `system.history.add` for counts per day.
   `data` in the package is what an app starts with.
4. **A screen may have `keys`:** an action for a click or a hold of `plus` and `minus`, and for a click of `power`. BUI does not know them; the
   device takes them out. Without any, `+` and `-` scroll and power switches the screen off.
5. **Inputs can be reached from there:** `system.input.next` selects one, `system.input.step` changes it, `system.page.scroll` scrolls.
6. **BUI gets `progress`** (1.4), a bar or a ring, because any client can use one.
7. Pomodoro is a package. The demo Glass is gone, and Hello stays only as the starter for native modules, which remain a tool for developers.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A script language in packages | Anything is possible | Auditing code instead of data: refused in ADR-0050 already |
| A Pomodoro service in the system | A tiny package | The next app needs another service |
| Buttons with a fixed meaning for all apps | Nothing to define | A timer wants to start with one, a form to change a number |
| Apps that come installed, but can be deleted | Something to try without an account | The owner wants a new device to be empty; can be added |

## Consequences

- Easier: an app can react to the end of its timer and to buttons without code, and the server still checks every action in advance.
- Harder: `api` is 2 now. Devices with older firmware keep the versions of the apps they have.
- Watch out: conditions are looked up again at every step. A step that changes a value also changes what the steps after it see.
- Watch out: `-` is the board's BOOT button. Held while the device starts, it keeps it from starting.
- Pomodoro starts with an empty history on a device that had the module. What the module had saved stays in flash, unread.
