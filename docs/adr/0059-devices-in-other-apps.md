# ADR-0059 · mosaic's devices reach other apps with their own token, for the few calls an app has for devices

- **Status:** Accepted (the owner's direction: Finexito on the desk; the details are this ADR's)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0023](0023-permissions-per-action.md), [ADR-0049](0049-device-sign-in.md), [ADR-0056](0056-apps-with-logic-are-written-in-c.md)

## Context

A device's token was good for mosaic's own API only; ADR-0049 left the rest to the first app that needs it. That is Finexito: the device shows the owner's tasks. A device lies on a desk, its
memory is not encrypted, and everybody can pick it up. It should be able to do what it shows, and nothing else.

## Decision

1. An app says what devices may do: `device_permissions` in identity's configuration, patterns of its own such as `todos.device.*`. Without any, tokens of devices are refused, as before.
2. Such a token is accepted only for paths under `/v1/device/` of the app's API. The gateway asks identity for every request, so that is checked in one place, before the app sees anything.
3. The app gets the owner as the caller, with those permissions only, and only as far as the owner has them. All of the owner's roles count for this
   (since 2026-12-31), although the session carries only the roles everybody has: the app's own list is the limit.
4. The calls are made for the device: one answer with all it shows, and one list of changes. No screens: the device's app is written in C and has its own.
5. The device keeps its changes until the server has them. Each sets a state or has an id, so it may be sent twice, and the last one wins.
6. A native module asks through `box_server_ask()`, which adds the token. The module never sees it.
7. Voice memos are in Finexito's database, not in the bucket: they are small, private, and gone with their task.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| mosaic's server asks Finexito for the device | The token stays for one app | mosaic would have to know every app that comes to the device |
| Accept the token everywhere, as the web's | Nothing to build | A device from the desk could read and delete everything |
| Finexito's own screens (BUI) on the device | Nothing new on the device | Made for a large screen; no timer, no recording, nothing without a network |

## Consequences

- Easier: the next app on the device needs one line of configuration and a few calls of its own.
- Watch out: whoever holds the device sees the tasks in it. Removing it on the website ends its access, but what it has already loaded stays in its memory until the app is deleted.
- Watch out: `forward_auth` sends the path without the app's prefix, because `uri strip_prefix` runs first. Identity's check depends on that.
