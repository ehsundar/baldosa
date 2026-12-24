# Wi-Fi

**Summary.** The owner chooses a network on the device and types its password there. Until then everything on the device works, except what comes from the internet. Decision:
[ADR-0057](../../docs/adr/0057-wifi-is-set-up-on-the-device.md).

## A new device

| | Without Wi-Fi | Needs Wi-Fi |
|---|---|---|
| Works | Every installed app, timers and alarms, settings, time and date, what apps save | The account, the store, updates, notifications |

The home screen has a line for everything that is still to do, and each disappears by itself: **Connect to Wi-Fi**, **Set the time**, which happens [by itself](time.md) once there is Wi-Fi, and then **Add your account**. The store
and the account page lead to Wi-Fi as well, and any app can do so with `system.network.open`.

When a network is saved but the device did not reach the platform the last time it tried, for whatever reason, a small crossed-out cloud
stands next to the time on the home screen. A tap opens Wi-Fi. It goes with the next answer. (`net_is_cut_off()`; `network.online`
is something else: whether anything on the internet answered.)

## Choosing a network

```mermaid
flowchart TD
    list[Settings, Wi-Fi: networks nearby] --> kind{Which one?}
    kind -->|saved or without a password| join[Join]
    kind -->|new| type[Type the password] --> join
    join -->|works| save[Save it, go on with the start of the device]
    join -->|wrong password| type
    join -->|does not answer| say[Say so, and go back to the one before]
```

- A network is saved only after it has worked, 6 at most. If the password of a saved one was changed, the device asks for the new one. It does not try the old one again by itself for 10 minutes.
- "Connected, but the internet cannot be reached" appears 15 seconds after joining, if the server has not answered. Hotels with a sign-in page look like this: they cannot be used.
- Not possible: 5 GHz, networks with a user name, and those that hide their name.

The page is JSON in [Settings](../apps/settings/app.json); [`wifi.c`](../device/os/main/wifi.c) is behind it. Joining the strongest saved network at other times is [`box_wifi.c`](../device/components/box/src/box_wifi.c). A
password goes from the keyboard to the storage inside the system. No app, no log and no server sees it. It is saved unencrypted in the flash.

## The keyboard

`ui_entry_push()` in [`ui.h`](../device/components/ui/include/ui.h) is a page for one line of text, also for apps in C. The screen is 39 mm wide, so a key has less than 4 mm. That works because the key is shown above the
finger, sliding corrects it, and only lifting the finger counts. Holding the delete key goes on deleting.

## Trying it like a new owner

Forget the networks, restart, and go through it. `./dev run os` puts the ones of `wifi.local.json` back.

```bash
./dev wifi remove "My network"
```
