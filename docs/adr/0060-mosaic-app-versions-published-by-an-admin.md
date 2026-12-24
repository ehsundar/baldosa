# ADR-0060 · mosaic's store has JSON and C apps, releases upload versions, an admin publishes them, and a device's own changes win

- **Status:** Accepted (the owner's direction; the details are this ADR's)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0011](0011-bucket-first-public-reads.md), [ADR-0052](0052-releases-on-github-from-a-tag.md), [ADR-0053](0053-notifications-on-the-device.md)
- **Amends:** [ADR-0050](0050-mosaic-apps-are-bui-packages.md) §7, §8 and §10, and [ADR-0056](0056-apps-with-logic-are-written-in-c.md) step 6

## Context

The store had only JSON apps. They were compiled into the server, which published the newest version of each when it started, so a release changed what
every device got. Apps in C came over USB. The owner wants every kind of app in the store, builds from GitHub, publishing by hand in
the admin site, and installing from the website too. The truth about installs is mosaic's database, and a device has to work without the internet.

## Decision

1. **A version is a row that never changes** (`app_versions`): JSON or C, with its package, its icon and the commit it was built from. `apps.version` says which one the store offers.
2. **A release uploads, an admin publishes.** The release packs all apps, builds those in C whose version the server does not have, and uploads them. Nobody gets a version before an
   admin with `mosaic.admin.app.publish` offers it on the admin site. This holds for the system's own apps too. A development server still publishes what is compiled in.
3. **An admin may go back** to an older version, and devices follow, except for the system's own apps: there the newest one on the device stays.
4. **One question for every kind of app.** Devices ask the bucket for `<id>/app.json` with its ETag, as before. For an app in C, that file names a module next to it, its size and the
   API it needs, so nothing is downloaded that the device cannot run.
5. **Our key decides about C.** The server refuses a module that is not signed with the key devices know, and the device checks the signature again.
6. **Installs are the server's, and the device keeps a copy.** What is installed runs without a network. A deletion on the device is remembered there until the server has heard of it.
7. **The device wins.** The server applies what was done on the device first, whatever the time. An app deleted there stays deleted, also if the website installed it again meanwhile.
   The owner's rule for now.
8. **The website reaches devices through the poll they already have.** The answer about notifications carries a short text that changes with the list of apps. If it is
   another one, the device asks for the list.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| GitHub publishes at once | No step by hand | The owner wants to decide; a mistake reaches every device |
| Upload over HTTPS with a token for GitHub | Works without a release | Another secret and another way in; the release is on the machine anyway |
| Packages only in the bucket, rows without them | A smaller database | Two places that have to agree. All apps together have less than 1 MB |
| A time on every change, the newest wins | Closer to what people expect | Clocks of devices that were off; the owner chose the device |
| A connection that stays open for changes | At once | Power, and a server that holds connections, for something that happens rarely |

## Consequences

- Easier: a release cannot change what is on devices. What to offer, and going back, takes two clicks.
- Easier: Pomodoro, Finexito and Battleship can be in the store.
- Harder: after a release, somebody has to publish. The admin site shows which versions wait.
- Harder: a forgotten `version` is noticed late: the release says that it left the app out, and goes on.
- Watch out: raising `BOX_API_OLDEST` means a new version of every app in C, published before devices have the new system.
- Watch out: an app that is open is deleted only once it is closed.
- Watch out: the migration drops columns, so the binary from before it cannot run the store.
- Open: installing without a network, screens of the store without a network, and a finer rule for conflicts.
