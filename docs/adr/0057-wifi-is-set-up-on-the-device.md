# ADR-0057 · Wi-Fi is set up on the device itself, with a keyboard on its screen

- **Status:** Accepted (the owner's direction: a buyer has to get by alone; the way to do it is this ADR's)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md), [ADR-0050](0050-mosaic-apps-are-bui-packages.md) (system pages for what must not pass through an app)

## Context

Until now a network could only be saved over USB. Someone who buys the device has neither the tools nor the wish for that. The screen is 39 mm wide, about like a watch.

## Decision

1. The device lists the networks nearby, and the owner types the password on a keyboard on the screen ([Wi-Fi](../../mosaic/docs/wifi.md)).
2. The list is a JSON screen of Settings. The password page belongs to the system, so that no app sees a password.
3. A network is saved only once it has worked.
4. Nothing on the device waits for a network. The home screen says what is still to be set up, instead of an assistant that has to be finished first.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| The device opens a network of its own, and a phone enters the password on a web page | Typing on a phone | Leaving one's own Wi-Fi confuses many people, phones leave networks without internet, and it needs more memory and a web server |
| Bluetooth and an app on the phone | The smoothest way | Needs an app for two systems, and about 60 KB more RAM |
| A password as letters on wheels, like the six digits of pairing | Already there | A minute for one password |

## Consequences

- Easier: no phone, no cable, and it works in a new place too.
- Easier: C apps have a text entry now (`ui_entry_push()`, `BOX_API` 8).
- Harder: long passwords take patience. If that turns out to be a problem, a phone can still be added as a second way.
