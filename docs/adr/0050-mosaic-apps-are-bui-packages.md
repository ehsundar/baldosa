# ADR-0050 · mosaic's apps are packages of BUI screens, and the system is reached through `system.*` actions

- **Status:** Accepted (the owner's direction; the details are this ADR's); amended by [ADR-0056](0056-apps-with-logic-are-written-in-c.md): logic is C; and by [ADR-0060](0060-mosaic-app-versions-published-by-an-admin.md): an admin publishes versions, and apps in C are in the store
- **Date:** 2026-12-24
- **Builds on:** [ADR-0008](0008-own-sdui-protocol.md), [ADR-0011](0011-bucket-first-public-reads.md), [ADR-0048](0048-bui-on-the-device.md), [ADR-0049](0049-device-sign-in.md)
- **Amends:** [ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md): its store of modules is replaced; modules stay as a developer's tool over USB

## Context

The owner wants one language for every app on the device, and it is BUI: the launcher, the settings and the store too.
System apps are flashed with the firmware but must be changeable without a new one, the store above all. The settings
must work without an account; the store needs one. Installs are tracked on the server, packages live in the bucket,
and at start the device asks the bucket, by ETag, for newer ones. Later, other people write apps and we audit
their JSON.

BUI is data without expressions, and a screen from a package has no server that fills in today's values. The device has
hardware that BUI knows nothing about, and the owner does not want BUI to grow an action for each piece of it.

## Decision

1. **An app is a package:** one JSON file with a manifest and BUI screens ([Apps](../../mosaic/docs/apps.md)). It
   holds no code. The launcher (`home`), `settings` and `store` are packages like any other.
2. **BUI does not change.** Hardware and system functions are ordinary `call` and `submit` actions whose id starts with
   `system.`; the device runs those itself and never sends them anywhere.
3. **Values come from placeholders**, filled in by the device before the renderer sees the screen: `{{battery.percent}}`,
   `$each` to repeat and `$if`/`$unless` to leave out. They look values up. There are no expressions, and there will be none.
4. **Three layers.** *App:* screens, placeholders and its own saved values. *System service:* something small that goes
   on by itself (`system.timer.start`, `system.sound.play`). *System sheet:* a native page that the system puts over the app
   when something needs a hand-made control or must not pass through an app (`system.account.pair`, `system.clock.edit`).
   A new piece of hardware becomes a service or a sheet, never a BUI component.
5. **Permissions.** A package lists the capabilities it uses, and the device refuses the rest, also when a server's answer
   asks for them. Capabilities that change the device (`settings`, `wifi`, `apps`, `pairing`) are for system apps only. The
   server checks all of this before publishing, on the same rules.
6. **Screens from a server.** A package may name an API of the platform; a route that is not in the package is fetched from
   there. The store is such an app: its package holds little more than the door, so it changes with the server.
   An app that `requires: "account"` is not opened before the device is paired; the system shows the way.
7. **The bucket is the update channel.** A package is at `mosaic/apps/<id>/app.json`, always its latest version. The
   device asks with `If-None-Match` for each one it has. Flashed system packages are the fallback: a newer one from the bucket is
   used instead, and dropped if it cannot be read or crashes the device.
8. **Installs are rows on the server**, per device, and the device follows them: what is missing is installed, what is
   gone is removed. They belong to the pairing: another owner starts empty.
9. **Postgres is the truth, the bus does the writing.** Publishing an app, installing, removing, updating, pairing and
   releasing are bus events (`mosaic.app.*`, `mosaic.device.*`), and a subscription writes the bucket.
10. **Our own apps are compiled into the server** and published when it starts with a newer version. Releasing the
    server therefore releases the launcher, the settings and the store.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| New BUI components and actions for each device function | Typed, in the schema | BUI, the web and iOS carry things that only one client has |
| Every screen from the server | Nothing new to build | No settings and no launcher without a network |
| A script language or WebAssembly in the package | Apps could compute | Auditing code instead of data; a sandbox to maintain; breaks BUI's first rule |
| Keep native modules in the store | Full speed, anything is possible | A module can do anything the board can, so nobody else's could ever be offered |
| Ask the server which versions are new | One request | Updates stop with the server; the owner asked for the bucket |
| One catalogue file for all apps | One conditional request | Grows with the store, not with what is installed; changes for every device whenever any app does |

## Consequences

- Easier: an app is a file that a person can read in a minute, and the worst it can do is on its permission list.
- Easier: a change to the launcher, the settings or the store reaches devices without flashing.
- Harder: anything that computes needs a server or a new system service. Pomodoro stays a module for now.
- Harder: the placeholder rules exist twice, in Rust and in C. Both are held to `mosaic/contracts/template.json`.
- Watch out: packages are trusted because they come over HTTPS from our bucket. They are not signed; before other people
  publish, add a review state for versions and decide about signatures.
- Watch out: raising `api` hides an update from older firmware, which keeps the version it has.
