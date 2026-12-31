# mosaic on the platform

**Summary.** mosaic is a client of the Baldosa platform, next to the web and iOS. Its system firmware draws BUI screens
with the device's own UI kit, is paired with a person from both sides, and then installs apps from the store,
which are BUI screens as well. Decisions: [ADR-0047](../../docs/adr/0047-mosaic-lives-in-this-repository.md) (one repository),
[ADR-0048](../../docs/adr/0048-bui-on-the-device.md) (BUI), [ADR-0049](../../docs/adr/0049-device-sign-in.md) (pairing),
[ADR-0050](../../docs/adr/0050-mosaic-apps-are-bui-packages.md) (apps).

## Two kinds of app on the device

| | [App](apps.md) | [Module](modules.md) |
|---|---|---|
| Example | Launcher, settings, store, Timer | Tasks, Pomodoro, Battleship |
| Its screens | BUI, from its package or from a server | C code using `ui` and `box`, or BUI |
| Works offline | Yes, the screens in its package | Yes |
| Can do | What its permissions say | Anything the board can, so it has to be signed by us |
| Reaches the device | From the store; the system's own with the firmware | From the store, or over USB |

## Steps

| Step | State |
|---|---|
| 1. Draw BUI documents | Built: [`components/bui`](../device/components/bui) |
| 2. Pairing (ADR-0049, [pairing](pairing.md)): the server and the website | Live since 2026-12-24 |
| 2b. Pairing on the device: Settings, Account | Built |
| 3. Fetch screens and send actions over HTTPS, with idempotency keys and results | Built, used by the store |
| 4. Apps as packages of BUI screens; the store, installs and updates (ADR-0050) | Live since 2026-12-24 |
| 4b. Apps in C in the store, versions published by an admin, installs from the website ([ADR-0060](../../docs/adr/0060-mosaic-app-versions-published-by-an-admin.md)) | Live since 2026-12-24 |
| 5. Tasks as an app ([ADR-0059](../../docs/adr/0059-devices-in-other-apps.md)) | Live since 2026-12-24, in C |
| 5c. Scribe ([ADR-0073](../../docs/adr/0073-scribe-keeps-text-never-sound.md)): listening, live text in English and Persian | Built, tried on a board in English, not released |
| 5b. The wall of tiles as an app, and pictures for apps in C ([ADR-0061](../../docs/adr/0061-modules-read-the-public-bucket.md)) | Built, not released |
| 6. Pictures in BUI besides icons; text fields in BUI screens | Not started. The [keyboard](wifi.md#the-keyboard) exists |
| 6b. Notifications ([ADR-0053](../../docs/adr/0053-notifications-on-the-device.md)), buttons and named actions ([ADR-0054](../../docs/adr/0054-named-actions-and-buttons-in-packages.md)) | Live since 2026-12-24 |
| 7. Other people's apps: review and signatures | Not started |

## The BUI renderer

[`bui.h`](../device/components/bui/include/bui.h) draws a document into a page, and draws it again when it changes. The renderer
handles `dismiss` and `confirm` dialogs itself and hands every other action to its caller, with the form's values for `submit`.
The caller is [`runtime.c`](../device/os/main/runtime.c), which runs apps.

How BUI looks here, where it differs from the web:

- Toolbar and footer come after the body instead of staying in view: the screen is too small to give up room.
- Neighbouring rows form one card, as in a list.
- `choice` is always a list with a tick. `stepper` has a minus and a plus button.
- A list with `next` ends in **Show more**, which opens the next page.
- Text fields show their value and submit it unchanged. Icons of apps are drawn; other pictures show their description.
- What a package may rely on beyond that is in [Apps §2](apps.md#2-screens). A `toast` is not shown yet.
- Dates are shown in UTC, and relative dates as a date, until the device knows its time zone.
- `progress` (BUI 1.4), `meter` and `transcript` (BUI 1.9) are drawn, although the device asks servers for BUI 1.0 only: packages may use them, the last two with
  [live values](apps.md#3-placeholders). A transcript shows its times once a minute, in the time of the place.
- Unknown components show their `fallback`, or "Update the device to see this".

Show any document over USB, from `mosaic/device/`:

```bash
./dev screen ../../bui/contracts/bui-fixtures/component.button.json
```

Its actions are only printed to the console. Open every shared fixture on the board, which fails
if one does not open or crashes the board:

```bash
./dev fixtures
```
