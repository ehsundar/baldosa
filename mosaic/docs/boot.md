# Boot

**Summary.** The device's own start is code in the firmware: a splash screen while everything local loads, and the network behind it, for which nobody
waits. Every app has a start of its own, `boot` in its package, with steps that hold back its first screen and steps that do not. Decision: [ADR-0055](../../docs/adr/0055-boot-sequences.md).

## 1. The device

```mermaid
sequenceDiagram
    autonumber
    participant U as Screen
    participant D as Network task
    participant M as mosaic server
    participant B as Bucket
    U->>U: splash screen, apps load
    U->>D: boot_start()
    U->>U: launcher, ready to use
    D->>D: join Wi-Fi
    D->>M: POST /v1/devices
    D->>M: POST /v1/device/starts
    D->>B: newer apps?
    D->>M: which apps should be here? any notifications?
    D->>B: newer firmware?
    B-->>D: download
    D->>U: Restart now, or later?
```

| Situation | What happens |
|---|---|
| No network | Tried again after 1, 2, 4… minutes, at most 16. Everything local works |
| No network was ever saved | Looked at again every minute, without the radio |
| New firmware | Downloaded, then [offered](system.md#updates-of-the-system) |

It is in [`boot.c`](../device/os/main/boot.c).

## 2. When devices are on

`POST /v1/device/starts`, signed like every [device request](pairing.md#3-the-device-api), once after each start:

```json
{ "model": "esp32-s3-touch-amoled-2.16", "firmware": "21", "api": 3, "reason": "power_on", "failed_update": "22" }
```

`reason` is `power_on`, `restart`, `update`, `crash` or `other`. `failed_update` is a version that did not work, so the one before is back; it is left out otherwise.
Each start is a row in `device_starts`. Asking for notifications extends the last one, at most once a minute, so a row says from when until when the device was on. The bus has `mosaic.device.started`.

The website says whether a device is switched on now. For all of them, on the machine with the server's configuration:

```bash
just run mosaic devices
```

| Setting | Default | Meaning |
|---|---|---|
| `[activity] touch_secs` | 60 | How often the last start is extended |
| `[activity] online_secs` | 300 | A device that was heard of this recently is on |
| `[activity] keep_days`, `prune_secs` | 90, daily | How long starts are kept |

## 3. An app

```json
"boot": {
  "sync": [{ "type": "call", "action_id": "profile.load" }],
  "async": [
    { "$if": "data.dirty", "type": "call", "action_id": "profile.save" },
    { "$if": "timer.running", "type": "call", "action_id": "system.screen.keep_on", "params": { "on": true } }
  ]
}
```

- They run whenever the app opens. **The launcher's run when the device starts.** Changing them there needs only a new `home` package, not a new firmware.
- `sync` comes first and holds back the first screen, which shows *Loading*. `async` begins after that, behind the screen.
- Steps are those of [`actions`](apps.md#2a-actions-of-an-app), only `call`: something of the system, a list of the app's own (`app.<name>`), or an action of its server. They run one after the other, and
  each waits for the server's answer. The answer's `then` can save what came, with `system.data.set`.
- If a `sync` step fails, or all of them take more than 15 seconds, the page says so and offers **Try again**. The launcher opens all the same.
- If an `async` step fails, the next one runs and nobody is told.
- It needs `"api": 3`.
