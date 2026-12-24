# ADR-0053 · Notifications reach mosaic by polling, wait on the server, and belong to an app

- **Status:** Accepted (the owner's direction; the details are this ADR's)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0030](0030-messaging-service.md), [ADR-0041](0041-every-queue-is-the-bus.md), [ADR-0044](0044-http-to-ask-bus-to-tell.md), [ADR-0049](0049-device-sign-in.md), [ADR-0050](0050-mosaic-apps-are-bui-packages.md)

## Context

Other parts of the platform should be able to send, schedule or send in batches a message that shows up on a mosaic device, with a
sound, and that opens the right screen of an app when it is tapped. The owner prefers polling to a WebSocket, wants
devices that were away to catch up, and nothing stored on the device: a page of old notifications, if there is ever one, reads the server.

The device has one network task, about 160 KB of free internal memory with the radio off, and a battery.

## Decision

1. **A notification belongs to an app** and names one of its routes. The system's own belong to the launcher, `home`. A tap opens the app
   there. If it is not installed, the store opens at its page.
2. **The device polls** `POST /v1/device/notifications`: one request reports what was shown and opened, and brings what is waiting. The server's
   answer says when to ask next: 30 seconds with power from USB, when the radio and the connection stay on, and 120 on the battery, when they do not. Without
   an answer the device waits twice as long each time, up to ten minutes.
3. **The server keeps them** (`mosaic.notifications`): waiting until shown or three days old, then as history for thirty days. It repeats
   one until the device has reported it, so nothing is lost by a restart or a missing network.
4. **People are reached through messaging:** a channel `device` next to `email`, with the same templates, wording, consent, schedules and campaigns.
   Messaging publishes `messaging.device.notify`; mosaic turns it into a row for each of the person's devices.
5. **Devices are reached through mosaic:** by code, by installed app, or all of them, with `baldosa mosaic notify`, now or at a time. The bus holds what is sent later.
6. **No buttons in notifications,** no page of old ones, no settings per app yet.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| WebSocket | Arrives at once | A second task and secure connection in scarce memory; the radio always on; reconnecting is code of its own |
| Long polling | Arrives at once | Blocks the one network task, or needs a second one |
| Everything through messaging | One door | Messaging knows people, not devices or what is installed on them |
| Keeping a list on the device | Readable without a network | Little space, and two truths |

## Consequences

- Easier: a new pace, or another reason to notify, needs no new firmware.
- Harder: up to 30 seconds late, up to two minutes on the battery.
- Watch out: one request every 30 seconds for each device. It is one small query; with thousands of devices, raise `poll_secs`.
- Watch out: with power from USB the radio stays on, which leaves less internal memory to everything else.
