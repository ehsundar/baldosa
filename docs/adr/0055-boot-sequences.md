# ADR-0055 · The device's boot sequence is code in the firmware; every app has a boot of its own in its package

- **Status:** Accepted (the owner's design; the details are this ADR's)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0050](0050-mosaic-apps-are-bui-packages.md), [ADR-0051](0051-mosaic-firmware-updates.md), [ADR-0053](0053-notifications-on-the-device.md), [ADR-0054](0054-named-actions-and-buttons-in-packages.md)

## Context

At its start the device has to join Wi-Fi, tell the server that it is there, and look for new apps and new firmware. Some of that could be
described in JSON, so that it changes without a new firmware. But a mistake there could cut a device off from the very updates that would repair it.
Apps have things to do at their start as well: some before anyone may use them, others on the side. The launcher is an app too.

## Decision

1. **The system's sequence is hard-coded** ([`boot.c`](../../mosaic/device/os/main/boot.c)) and ships with the firmware.
2. **Only what is local is waited for.** The splash screen is on while apps load. Wi-Fi is joined behind it, and nobody waits for the network. When it is there, in this
   order: register, report the start, update the apps, ask for notifications, look for new firmware. Without a network it is tried again, after one minute and then less and less often.
3. **New firmware** is downloaded in the background. Then the user is asked: restart now, or later, which is the next start. The device looks at every start and once a
   day. A version that failed twice is not tried again.
4. **Every start is a row on the server** (`mosaic.device_starts`): model, firmware, reason, and until when the device was heard of. That says which device was on when. There is no token for
   notifications to register: a device is known by its hardware id and secret, and asks by itself.
5. **An app's `boot`** is part of its package: `sync` steps hold back its first screen, `async` steps run behind it. They are steps as in `actions`, and run whenever the app opens.
   The launcher's run when the device starts, so what should happen then can be changed through the bucket.
6. The first screen waits at most 15 seconds, then says so and offers to try again. The launcher never waits longer: it is the way to everything else.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| The system's sequence in JSON | Changes without a firmware | A mistake can cut off updates; nothing in it changes often |
| Waiting for Wi-Fi on the splash screen | Everything is up to date when it opens | Seconds of waiting at every start, and longer without a network |
| Every app's `boot` at the start of the device | Apps could prepare things | The start gets slower with each app; nobody has asked for it |

## Consequences

- Easier: a device keeps its firmware up to date without a cable, once it has this one.
- Easier: an app can fetch what it needs before it shows anything, without code.
- Harder: `api` is 3 for packages with a `boot`. Older devices keep the version of the app they have.
- Watch out: `sync` steps that need the server keep an app closed while there is no network. Use them only for apps that are nothing without it.
