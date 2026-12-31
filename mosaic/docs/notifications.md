# Notifications

**Summary.** A notification is a title, a text and a sound that a device shows over whatever is open. It belongs to an app, and a tap opens
that app at a route. Devices ask the server for them, every 30 seconds on power. The server keeps what is waiting and the history; the device
stores nothing. Decision: [ADR-0053](../../docs/adr/0053-notifications-on-the-device.md).

## 1. What it is

| Field | Rule |
|---|---|
| `app` | The id of an app that is in the store. `home` is the launcher: use it for what is the system's |
| `route` | A screen of that app, such as `/start/10`. Begins with `/`, at most 127 bytes |
| `title` | 1 to 60 characters |
| `text` | At most 180 characters, may be empty |
| `sound` | `notice` (default), `up`, `down`, `tick` or `none` |

It is for a **person** or for a **device**. A person's notification is handed out only while the device is theirs, so the next owner never
sees it. One for a device stays with the device, whoever owns it, and also reaches devices that nobody has paired.

## 2. How it gets to a device

```mermaid
sequenceDiagram
    autonumber
    participant S as messaging, or the CLI
    participant B as Bus
    participant M as mosaic server
    participant D as Device
    S->>B: messaging.device.notify, or mosaic.notification.requested
    B->>M: one row for each device
    D->>M: POST /v1/device/notifications {}
    M-->>D: what is waiting
    D->>D: sound and banner
    D->>M: {shown: [id], opened: [id]}
    M->>B: mosaic.notification.opened
```

- **At least once.** The server repeats a notification until the device reports it as shown, and the device repeats its report until the
  server has answered. The device ignores ids it already has.
- **Once per request.** The same dispatch or bus message again adds nothing to a device that has it.
- **Devices are looked up when the message is handled.** One paired later does not get it.
- **Three days.** What was not shown by then never is.
- A notification that breaks the rules of §1 is dead at once, with the reason, in the Bus section of the admin site.

## 3. The device API

`POST /mosaic/api/v1/device/notifications`, signed like every [device request](pairing.md#3-the-device-api), with or without an owner:

```json
{ "shown": ["01a2…"], "opened": [] }
```

Both lists may be left out and have at most 32 ids. Ids that are not this device's are ignored. Opened implies shown, and only the first time counts. The
answer has what this device has not shown yet, the oldest first, at most five:

```json
{
  "notifications": [
    { "id": "01a2…", "app": "timer", "route": "/start/10", "title": "Time for a break?", "text": "Tap to start.", "sound": "notice" }
  ],
  "poll_secs": 30,
  "battery_poll_secs": 120,
  "apps": "e3b0c44298fc1c14"
}
```

`apps` is not about notifications: it changes when the owner has installed or deleted an app on the website ([Apps §7](apps.md#7-the-store-and-installs)). It is `null` without an owner.

`poll_secs` and `battery_poll_secs` say when to ask again, so the pace changes without new firmware.

## 4. Send one

**To people, through messaging.** A template with the channel `device` reaches every device the person has paired
([Messaging](../../messaging/docs/messaging.md)). Apps ask for it like for any other message. For many people at once, send a campaign with
the template `mosaic.notice` from the admin site: it takes the headline, the message, the app and the route.

**To devices, from the command line,** on the machine with the server's configuration:

```bash
just run mosaic notify --title "Time for a break?" --text "Tap to start." --app timer --route /start/10 --with-app timer
```

| Audience, exactly one | Reaches |
|---|---|
| `--device ABCD-EFGH …` | Devices by the code they show |
| `--user <id> …` | The devices of these people |
| `--with-app timer` | Devices with this app. One of the system's own is on every device |
| `--everyone` | Every device, paired or not |

`--at 2027-01-31T09:00:00Z` sends it then: the message waits on the bus, and the audience is looked up at that time. To cancel it, skip its
delivery in the Bus section. The command refuses a notification that breaks the rules, an unknown code and a time that has passed.

## 5. On the device

[`notify.c`](../device/os/main/notify.c) asks six seconds after the start, then as often as the server says. Without an answer it waits twice as long each time, up to ten
minutes. With power from USB the radio stays on in between; on the battery it is switched off after 15 seconds.

- **The card** comes in at the top over whatever is open, native modules too, wakes the screen and plays its sound. Several come one after the other.
- **A tap** opens the app at the route. If the app is not installed, the store opens at its page. A swipe up or sideways puts it away.
- **It goes by itself** after 8 seconds if someone used the device within the last 30. Otherwise it stays, also while the screen is off, until somebody does. The server hears that a card was shown when it goes, so one that nobody saw
  before the device [switched itself off](system.md#switching-off) comes again.
- **Nothing is stored.** At most 16 are waiting in memory, and the rest stay on the server.
- The end of a timer is shown the same way, without the server.
- At volume 0 there is no sound.

Show one over USB, without a server:

```bash
./dev send "notify timer /start/10 Time for tea"
```

## 6. Configuration

| Setting | Default | Meaning |
|---|---|---|
| `[notifications] poll_secs`, `battery_poll_secs` | 30, 120 | How often devices ask, on power and on battery |
| `[notifications] ttl_secs` | 3 days | How long one waits to be shown |
| `[notifications] keep_days`, `prune_secs` | 30, daily | How long the history is kept, and how often older ones are deleted |
| `[limits.notifications] title`, `text`, `route_bytes` | 60, 180, 127 | The rules of §1 |
| `[limits.notifications] per_poll`, `report_ids` | 5, 32 | Notifications in one answer; ids in each list of a report |

## 7. The table and the events

`notifications` has one row for each device and request: whom it is for (`user_id`, null for the device), the contents, and when it was created,
expires, was shown and was opened. It is the history as well. A page of past notifications would be a [BUI](../../bui/docs/server-driven-ui.md)
screen that the server reads live from this table, with nothing kept on the device. There is none yet.

| Topic | Payload |
|---|---|
| `mosaic.notification.requested` | `{notification, to}`, with `to` one of `{devices: [id]}`, `{users: [id]}`, `{app}` and `{everyone: true}`. Devices are ids, because an erased device gets a new code |
| `mosaic.notification.opened` | `{notification_id, device_id, user_id, app_id, request_id}`, the first time. `request_id` is messaging's dispatch, or the message above |

Other apps can subscribe to `mosaic.notification.opened`. Nothing is published when one is only shown.

## Open questions

- Quiet hours, or a person switching off the notifications of one app.
