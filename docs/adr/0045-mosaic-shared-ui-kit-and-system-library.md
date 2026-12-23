# ADR-0045 · mosaic: all device apps on a shared UI kit and system library

- **Status:** Accepted
- **Date:** 2026-12-23
- **Was:** ADR-0002 of the mosaic repository, before it moved here ([ADR-0047](0047-mosaic-lives-in-this-repository.md))

## Context
All apps target one board, the Waveshare ESP32-S3-Touch-AMOLED-2.16, and need the same things: a consistent interface, storage, sound, a clock, screen dimming and settings. The owner wants a UI/UX system that follows Apple's look plus a useful system library, so that the same things are not developed over and over again.

Constraints:

- C or C++ with ESP-IDF and LVGL 9, drawn in software on a 480 × 480 screen.
- The repository is public, so everything bundled must be freely licensed. Apple allows its San Francisco font only for mock-ups of software running on its own operating systems ([licence](https://developer.apple.com/fonts/), checked 2026-12-23).

## Decision
1. Every app uses two shared components: `mosaic/device/components/ui` (prefix `ui_`) and `mosaic/device/components/box` (prefix `box_`).
2. `ui` depends only on LVGL and contains no hardware or ESP-IDF code. `box` wraps the board's services and may use `ui`, never the other way round.
3. Apps do not style raw LVGL widgets or start the display, storage or audio themselves. Anything a second app could use goes into a shared component.
4. The design follows watchOS, because the screen has almost the size and pixel density of an Apple Watch. The rules are in [ui.md](../../mosaic/docs/ui.md).
5. Text uses Inter (OFL-1.1) and icons use Phosphor (MIT), not Apple's San Francisco or SF Symbols.
6. `ui` and `box` live in this repository and are not versioned separately. All apps use their current state.

## Alternatives considered
| Option | Pros | Cons |
|---|---|---|
| Two shared components on LVGL | One look, small apps, clear split between interface and hardware | We maintain it ourselves; changes affect all apps. **Chosen** |
| Each app uses LVGL and the board package directly | No shared code to maintain; apps are independent | Repeats the same work and lets apps drift apart, which is what the owner wants to avoid |
| One combined component | Only one thing to include | Mixes design with drivers, so the interface could not be reused or tested without the board |
| LVGL's default theme with a few colours changed | Very little code | Does not look like Apple's design, and still leaves navigation, settings lists and system services to every app |
| ESP-Brookesia, used in Waveshare's phone-style example | Ready-made launcher and app framework | Android-like phone interface, and a large framework to adapt. Judged from Waveshare's description, not tried here |

## Consequences
**Easier**
- A new app starts with navigation, settings, sound, storage and dimming in place.
- A fix or design change reaches every app at its next build.
- Every app can be operated and photographed over USB with `./dev send` and `./dev shot`.

**Harder**
- Changing a shared function can break any app, so every app that uses it must be rebuilt and checked.
- Apps depend heavily on `ui_*` and `box_*`. Replacing LVGL or the board would mean rewriting these components.
- The fonts add about 1.3 MB of generated source code to the repository, and cover Western European languages only.

**Risks to watch**
- The components filling up with options nobody uses. Add something when an app needs it, not before.
- `box` becoming a dumping ground. Split it if unrelated parts start to depend on each other.
