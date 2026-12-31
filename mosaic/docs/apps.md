# Apps

**Summary.** An app on mosaic is one JSON file: a manifest and BUI screens with placeholders for live values. It holds no
code. The launcher, the settings and the store are apps too. What an app can do beyond drawing is a list of `system.*`
actions that it needs permission for. Packages are in the public bucket, the device asks there for newer ones, and the
server keeps what is installed where. Decision: [ADR-0050](../../docs/adr/0050-mosaic-apps-are-bui-packages.md).
Apps in C, for what BUI cannot do, are in [modules](modules.md); they share the store, installs and updates (§6 to §9,
[ADR-0060](../../docs/adr/0060-mosaic-app-versions-published-by-an-admin.md)).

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
| `{ "$live": "listen.level" }` | The value while it changes, up to 20 times a second. See below |
| `"$each": "apps.all"` in an entry of a list | The entry once for each, as `item`. With one object instead of a list: once |
| `"$if": "account.paired"`, `"$unless": …` in an object | The object, if the value is there and not false, 0 or empty. Both together: both must hold |

A path may contain placeholders itself: `"$each": "apps.by_id.{{route.id}}"`.

**Live values.** A screen is drawn again from the start when one of its values changes, at most four times a second. That is too slow for a sound and would move
the words from under a reader's eyes. With `$live` only that component follows the value:

```json
{ "type": "meter", "label": "How loud it is", "value": { "$live": "listen.level" } },
{ "type": "transcript", "label": "What was said", "lines": { "$live": "listen.lines" }, "open": { "$live": "listen.open" }, "empty": "What is said appears here." }
```

- It works for `value` of `meter`, and `lines` and `open` of `transcript`, at most four such components on a page, from `"api": 6` on. Everywhere else the check refuses it.
- The values made for it are `live` in `system.json`.
- A page that shows its end stays at its end when a transcript gets longer. So put what should stay in view, such as the meter, below the transcript.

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
| `listen` | `listen.on`, `.recording`, `.problem`; live: `.level`, `.lines`, `.open` | `system.listen.start`, `.stop`, `.toggle`: speech goes to [Scribe](../../scribe/docs/scribe.md), which answers with the words and keeps them as a session, with the sound if `record` is true. One for the whole device: it goes on behind other apps with a red dot on every screen, a wide one while the sound is kept, and is off after a restart |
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
mosaic/apps/<id>/app.json       the version in the store: the package with its icon, or where the module is
mosaic/apps/<id>/<version>.app  an app in C
mosaic/apps/<id>/icon.png       for the store and the website
```

For an app in C, `app.json` is short. `api` is its `BOX_API`, so a device does not download what it cannot run:

```json
{ "id": "pomodoro", "name": "Pomodoro", "version": 9, "api": 9, "module": { "file": "9.app", "size": 53404 } }
```

Once Wi-Fi is there after a [start](boot.md), and then once a day, the device registers and asks for each `app.json` it has with `If-None-Match`. A `304` costs 20 ms. Another
version replaces the present one in one step, also an older one, if the store went back to it. The device keeps an app it cannot use, or whose `api` is too new, as it is. The same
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
    M-->>D: {apps: [timer], revision}
```

The table `installs` says which apps a device should have. `POST /v1/device/apps` is also sent at every start: the device says what it has and what was deleted on it, gets the
list, and follows it. An app that was withdrawn from the store disappears from the device. Without an owner the answer is `409 not_paired`, and the device keeps everything.

**On the website,** a device's page has its apps and **Get apps**. The actions are the store's, `store.install` and `store.remove`, with the device as `id`. The device
notices when it next asks for [notifications](notifications.md#3-the-device-api): `apps` in the answer is another text once the list is another. That is within half a minute on power and two minutes on
the battery. An app that is open is deleted after it is closed.

**Without a network,** everything installed works, and apps can be deleted. The device remembers what was deleted until the server has heard of it. Getting an app needs a network.

**When both sides have changed something, the device wins.** The server first applies what was deleted on the device, and only then makes the list. An app that was
deleted there and installed again on the website meanwhile stays deleted.

- Apps belong to the pairing. The same person gets them back; another owner starts without them.
- What was installed over USB is left alone.
- At most 24 apps on a device, and the other limits: `[limits.apps]`.

## 8. Versions and publishing

```mermaid
flowchart LR
    G[Release on GitHub] -->|uploads new versions| V[(app_versions)]
    V -->|admin: Publish| S[(apps.version)]
    S -->|bus| B[Bucket] --> D[Devices]
```

**A release uploads** ([`platform/apps.sh`](../../platform/apps.sh)): every app of `mosaic/apps`, and those of `mosaic/device/apps` whose version the server does not have (`GET /v1/apps`), built and
signed with the firmware. Raise `version` in `app.json` with every change: a version never changes, and the release leaves out one that is there with other contents, with a line in its log.

**An admin publishes** on the admin site, **mosaic, Apps** ([admin](../../admin/docs/admin.md)). *Version 10 waits* marks an app with a newer version than the one in the store. Any version can be
published, also an older one. **Take out of the store** deletes the app from every device; its versions stay. This needs the role `mosaic.admin` or `admin`: `mosaic.admin.view`,
`mosaic.admin.app.publish` and `mosaic.admin.app.withdraw`.

**The launcher, Settings and Store** are published in the same way, and also come with the firmware. They cannot be taken out, and devices do not go back to an older version of them.

**From the command line,** on the machine with the server's configuration. A path is a folder with `app.json` and `icon.png`, an `.app` file with a `.png` of the same name next to it, or a folder of these:

```bash
just run mosaic upload mosaic/apps/timer mosaic/device/apps/pomodoro/build/pomodoro.app
```

```bash
just run mosaic publish pomodoro 9
```

```bash
just run mosaic apps
```

```bash
just run mosaic withdraw pomodoro
```

`upload --publish` does both. A development server has the apps of `mosaic/apps` in its store from the start ([`builtin.rs`](../server/src/builtin.rs)), and there a version may change.

## 9. Events

Every change is on the [bus](../../bus/docs/bus.md), published in its transaction. Payloads: [`events.rs`](../server/src/events.rs).

| Topic | Key |
|---|---|
| `mosaic.device.registered`, `.started`, `.paired`, `.released`, `.renamed` | device |
| `mosaic.app.uploaded`, `.published`, `.withdrawn` | app |
| `mosaic.app.installed`, `.uninstalled`, `.updated` | device |
| `mosaic.firmware.published`, `.withdrawn` ([firmware](firmware.md)) | `firmware` |
| `mosaic.notification.requested` ([notifications](notifications.md)) | none |
| `mosaic.notification.opened` | device |

## Open questions

- Before other people publish: who may submit, and signed packages.
- Getting an app, or looking at the store, without a network. A finer rule for conflicts than "the device wins".
- Asking for a permission when it is first used, instead of showing the list in the store.
- Text fields in BUI screens. The [keyboard](wifi.md#the-keyboard) is there.
