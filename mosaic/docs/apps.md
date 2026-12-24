# Apps

**Summary.** An app on mosaic is one JSON file: a manifest and BUI screens with placeholders for live values. It holds no
code. The launcher, the settings and the store are apps too. What an app can do beyond drawing is a list of `system.*`
actions that it needs permission for. Packages are in the public bucket, the device asks there for newer ones, and the
server keeps what is installed where. Decision: [ADR-0050](../../docs/adr/0050-mosaic-apps-are-bui-packages.md).
Native code, for what BUI cannot draw, is in [modules](modules.md).

## 1. Write one

A folder in [`mosaic/apps`](../apps) with two files. Its name is the app's id: a-z, 0-9 and `_`, a letter first, at most 15
characters, for ever.

| File | Contents |
|---|---|
| `app.json` | The manifest and the screens |
| `icon.png` | 124 × 124 pixels, made from `icon.svg` by `./dev icon <app>` ([drawing icons](modules.md#icons)) |

```json
{
  "id": "counter",
  "name": "Counter",
  "summary": "Counts anything, one tap at a time, and remembers it.",
  "version": 1,
  "api": 1,
  "permissions": ["storage"],
  "screens": {
    "/": {
      "title": "Counter",
      "body": [
        { "type": "text", "style": "title", "text": "{{data.count}}" },
        { "type": "button", "label": "Count",
          "action": { "type": "call", "action_id": "system.data.add", "params": { "key": "count", "by": 1 } } }
      ]
    }
  }
}
```

| Field | Meaning |
|---|---|
| `version` | A whole number that goes up with every release |
| `api` | The system it was made for: `api` in [`system.json`](../contracts/system.json). Older devices refuse it |
| `permissions` | Capabilities it uses, §4. The store shows them |
| `requires` | `"account"`: the device must be paired. If it is not, the system shows the pairing page first |
| `data` | What the app has saved before it saves anything: `{"focus": 25}`. At most 2 KB |
| `actions` | Named lists of actions, §2a |
| `boot` | What happens when the app opens ([Boot §3](boot.md#3-an-app)) |
| `server` | A platform API with the screens and actions that are not in the package, §5 |
| `screens` | By route. A part `:name` matches anything and is `{{route.name}}`. `/` comes first |

Check it, then try it on the board over USB, without a store:

```bash
just run mosaic check mosaic/apps/counter
```

```bash
just device run counter
```

## 2. Screens

They are [BUI](../../bui/docs/server-driven-ui.md) screens. `id`, `route`, `presentation` and `bui` may be left out. The
device draws BUI 1.0, and these rules are its own:

- An `hstack` with `wrap` whose children are `card`s is a grid of tiles, three to a line. The launcher is one.
- A `form` whose own `submit` is a `system.*` action runs it whenever something in the form changes, as settings should.
  Every other form waits for its button.
- `navigate`, `dismiss`, `refresh`, `call` and `submit` work. Everything that needs a browser or a keyboard does not, and the
  check refuses it: `open_url`, `share`, `copy`, `text_field`, `text_area`, `native`, `embed`.
- The only pictures are icons of apps.

A screen is drawn again when one of its values changes, but not under a finger, behind a dialog, or over a form that is
half filled in.

**Buttons.** A screen says with `keys` what the buttons on the case do while it is in front:

```json
"keys": {
  "plus": { "click": { "type": "call", "action_id": "app.toggle" }, "hold": { "type": "call", "action_id": "app.skip" } },
  "minus": { "click": { "type": "navigate", "route": "/week" } },
  "power": { "click": { "type": "call", "action_id": "system.input.next" } }
}
```

- Any action works, with placeholders. `plus` and `minus` have `click` and `hold` (0.6 s); without a `hold`, holding repeats the click. `power` has only `click`.
- What a screen leaves out does the usual: `plus` scrolls up, `minus` down, `power` switches the screen off. This also holds for screens from a server.
- While the screen is off, a button only switches it on. While a dialog is open, buttons do nothing.
- For forms: `system.input.step` with a `name` changes that stepper, toggle or choice by `by` steps, or on and off. Without a `name` it changes the
  selected input, and scrolls if there is none. `system.input.next` selects the next one. Settings uses these three.

Try them without touching the case: `./dev send "key plus"`, `"key minus long"`, `"key power"`.

## 2a. Actions of an app

`actions` in the package has lists of actions by name, and `app.<name>` runs one from anywhere an action can be: a tap, a button, or the end of a timer.

```json
"actions": {
  "toggle": [
    { "$if": "timer.active", "type": "call", "action_id": "system.timer.toggle" },
    { "$unless": "timer.active", "type": "call", "action_id": "app.start" }
  ],
  "start": [
    { "type": "call", "action_id": "system.timer.start",
      "params": { "minutes": { "$value": "data.focus" }, "label": "Focus", "done": "app.finished" } }
  ],
  "finished": [{ "type": "call", "action_id": "system.history.add", "params": { "key": "sessions", "by": 1 } }]
}
```

- Placeholders and conditions are looked up when a step runs, so a step sees what the ones before it have changed.
- A list may run another one, four deep at most.
- `done` of a timer also runs while the app is closed. Then only `call` works, and there is no page to change.
- For more logic than this, write the app [in C](modules.md) and keep its screens in JSON, as Pomodoro does.

## 3. Placeholders

They look values up; there is nothing to compute with. The rules are in Rust and in C, and
[`template.json`](../contracts/template.json) has a case for each.

| Written | Becomes |
|---|---|
| `"{{battery.percent}}%"` | Text. A missing value is an empty text |
| `{ "$value": "settings.volume" }` | The value with its type, for a `stepper`, a `toggle` or a parameter. A missing one leaves the field out |
| `"$each": "apps.all"` in an entry of a list | The entry once for each, as `item`. With one object instead of a list: once |
| `"$if": "account.paired"`, `"$unless": …` in an object | The object, if the value is there and not false, 0 or empty. Both together: both must hold |

A path may contain placeholders itself: `"$each": "apps.by_id.{{route.id}}"`.

## 4. What the system offers

[`contracts/system.json`](../contracts/system.json) has every value and action with its parameters. The server checks
packages against it, and the device checks again when an action runs, also one that a server's answer asks for.

| Permission | Values | Actions |
|---|---|---|
| none | `clock` ([how it is set](time.md)), `battery`, `network.online`, `network.set_up` (a network was saved), `app`, `route`, `account.paired` | `system.app.close`, `system.network.open` (the Wi-Fi settings), `system.page.scroll`, `system.input.next`, `.step` |
| `sound` | | `system.sound.play`; `system.sound.notes` plays a melody: `{"notes": "C5 E5 G5:2", "ms": 150}` |
| `screen` | | `system.screen.keep_on`, `.wake`, `.off` |
| `motion` | `motion.up` is the edge that is on top: `top`, `right`, `bottom` or `left`; `motion.face_down` | |
| `microphone` | `microphone.level`, 0-100. Nothing is recorded | |
| `timer` | `timer`, the app's own | `system.timer.start`, `.toggle` (pause and go on), `.stop`: one timer for each app; it rings over any app |
| `storage` | `data`, the app's own; `history` | `system.data.set`, `.add` (starting again at `wrap`), `.toggle`, `.clear`; `system.history.add` counts per day for a week, once the date is set. 4 KB of JSON, deleted with the app |
| `account` | `account.owner` | |
| `settings` ● | `settings`, `device` | `system.settings.set`, `system.clock.edit`, `system.update.restart` |
| `wifi` ● | `wifi`, what the [Wi-Fi](wifi.md) page shows | `system.wifi.scan`, `.join`, `.remove` |
| `apps` ● | `apps.all`, `apps.by_id` | `system.apps.open`, `.install`, `.remove`, `.sync` |
| `pairing` ● | `pairing` | `system.account.refresh`, `.pair`, `.release` |

● Only for the system's own apps, which are those in the firmware.

**Adding something, such as another sensor.** Decide which of the three it is ([ADR-0050](../../docs/adr/0050-mosaic-apps-are-bui-packages.md) §4):

| Kind | When | Example |
|---|---|---|
| A value | An app shows it, and once a second is enough | `motion.up` |
| A service | The system does it, perhaps after the app is closed | `system.timer.start` |
| A sheet | It needs controls of its own or something the app must not see | `system.account.pair` |

Add it to `system.json` under a permission, and [to the C part](sdk.md#what-the-system-offers), to the table in [`system.c`](../device/os/main/system.c), and to this page. Raise `api`
there and `SYSTEM_API` in `system.h`, so that older devices refuse apps that use it. Something fast, such as a game that is steered by tilting,
is a [module](modules.md).

## 5. Screens from a server

With `server`, a route that is not in the package is fetched from `<server>/screens<route>`, and an action without `system.` is
sent to `<server>/actions/<id>`, both as BUI describes. The device signs in with its owner's access token. An action's
result may end in a `system.*` action, within the app's permissions.

Which APIs a package may name is `servers` in `[limits.apps]`. The **store** is such an app: its package has no screens at all, so
it changes with the server. Only mosaic's own API is also told which device is asking.

## 6. The bucket, and updates

```
mosaic/apps/<id>/app.json    the latest package, with the icon in it
mosaic/apps/<id>/icon.png    for the store and the website
```

Once Wi-Fi is there after a [start](boot.md), the device registers, then asks for each `app.json` it has with `If-None-Match`. A `304` costs 20 ms. A
new one replaces the old in one step. The device keeps an app it cannot use, or whose `api` is too new, as it is. The same
happens with **Settings, Apps, Check for updates**.

The system's own apps are in the firmware as well:

- A higher version from the bucket is used instead, and dropped once the firmware has the same or a newer one.
- If the device crashes while such a version is in front, it goes back to the one in the firmware and waits for the next version.

## 7. The store and installs

```mermaid
sequenceDiagram
    autonumber
    participant D as Device
    participant M as mosaic server
    participant B as Bucket
    D->>M: store.install {app}
    M->>M: installs row, mosaic.app.installed
    M-->>D: ok, then system.apps.install
    D->>B: GET apps/timer/app.json
    D->>M: POST /v1/device/apps {installed: {timer: 1}}
    M->>M: mosaic.app.updated
    M-->>D: {apps: [timer]}
```

`POST /v1/device/apps` is also sent at every start. The device says what it has and what was deleted on it, gets the list of what
it should have, and follows it. So an app deleted without a network is deleted on the server later, and one withdrawn from
the store disappears from the device. It answers `409 not_paired` without an owner; the device then keeps everything.

- Apps belong to the pairing. The same person gets them back; another owner starts without them.
- What was installed over USB is left alone.
- At most 24 apps on a device, and the other limits: `[limits.apps]`.

## 8. Publishing

**Our own apps** are compiled into the server ([`builtin.rs`](../server/src/builtin.rs)). When it starts, it publishes those whose `version` is
higher than what is in the store. To change the launcher, raise `version` in `mosaic/apps/home/app.json` and release the server.
While developing, the same version can be published again and again.

**Any other app**, on the machine with the server's configuration:

```bash
just run mosaic publish path/to/folder
```

```bash
just run mosaic withdraw its_id
```

Both change the row in `apps` and publish an event; the bus writes the bucket (`mosaic.packages`).

## 9. Events

Every change is on the [bus](../../bus/docs/bus.md), published in its transaction. Payloads: [`events.rs`](../server/src/events.rs).

| Topic | Key |
|---|---|
| `mosaic.device.registered`, `.started`, `.paired`, `.released`, `.renamed` | device |
| `mosaic.app.published`, `.withdrawn` | app |
| `mosaic.app.installed`, `.uninstalled`, `.updated` | device |
| `mosaic.firmware.published`, `.withdrawn` ([firmware](firmware.md)) | `firmware` |
| `mosaic.notification.requested` ([notifications](notifications.md)) | none |
| `mosaic.notification.opened` | device |

## Open questions

- Before other people publish: a review state for versions, who may submit, and signed packages.
- Asking for a permission when it is first used, instead of showing the list in the store.
- Text fields in BUI screens. The [keyboard](wifi.md#the-keyboard) is there.
