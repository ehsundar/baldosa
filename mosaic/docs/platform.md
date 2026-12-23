# mosaic on the platform

**Summary.** mosaic is a client of the Baldosa platform, next to the web and iOS. Its system firmware draws BUI screens
with the device's own UI kit, is paired with a person from both sides, and then shows any platform app without
installing anything. Decisions: [ADR-0047](../../docs/adr/0047-mosaic-lives-in-this-repository.md) (one repository),
[ADR-0048](../../docs/adr/0048-bui-on-the-device.md) (BUI), [ADR-0049](../../docs/adr/0049-device-sign-in.md) (pairing).

## Two kinds of app on the device

| | Platform app | Module |
|---|---|---|
| Example | Finexito | Pomodoro |
| Its screens | BUI from the server | C code using `ui` and `box` |
| Works offline | No | Yes |
| Reaches the device | By itself, once the person may use it | From the device's app store ([apps](apps.md)) |

## Steps

| Step | State |
|---|---|
| 1. Draw BUI documents | Built: [`components/bui`](../device/components/bui) |
| 2. Pairing (ADR-0049, [pairing](pairing.md)): the server and the website | Built, not in production |
| 2b. Pairing on the device: Settings, Account | Built, tried with a real device against a local server |
| 3. Fetch screens and send actions over HTTPS, with idempotency keys and results | Not started |
| 4. Finexito on the home screen; checkbox rows (BUI 1.1) | Not started |
| 5. Pictures in a format the device can decode; text input | Not started |
| 6. The device's app store served by the platform, with signed packages | Not started |

## The BUI renderer

[`bui.h`](../device/components/bui/include/bui.h) has one function: `bui_page_push()` opens a document as a page. The renderer
handles `dismiss` and `confirm` dialogs itself and hands every other action to its caller, with the form's values for `submit`.

How BUI looks here, where it differs from the web:

- Toolbar and footer come after the body instead of staying in view: the screen is too small to give up room.
- Neighbouring rows form one card, as in a list.
- `choice` is always a list with a tick. `stepper` has a minus and a plus button.
- A list with `next` ends in **Show more**, which opens the next page.
- Text fields show their value and submit it unchanged. Pictures show their description.
- Dates are shown in UTC, and relative dates as a date, until the device knows its time zone.
- Unknown components show their `fallback`, or "Update the device to see this".

Show any document over USB, from `mosaic/device/`:

```bash
./dev screen ../../bui/contracts/bui-fixtures/component.button.json
```

Actions are printed to the console, because step 3 does not exist yet. Open every shared fixture on the board, which fails
if one does not open or crashes the board:

```bash
./dev fixtures
```
