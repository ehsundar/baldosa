# Status

**Updated 2026-12-31, v0.1.36.** What exists and runs today, on one page. What is pending is on the [board](board.md); what was built when,
and how it was checked, is in the [history](history.md). `just state` shows what is not pushed or not released.

Everything is live on [baldosa.app](https://baldosa.app), in one process on one server ([infrastructure](../platform/docs/infrastructure.md)).
There are no active users yet, so data may still be thrown away when that makes a change simpler.

| Part | Today | Not there |
|---|---|---|
| [Baldosa](../tiles/docs/product.md), the wall (`tiles/`) | Live on the web: rent with coins, ads from the CMS, reminders. `baldosa.app` opens on the wall and installs as an app. A picture is chosen, framed and seen in its place before signing in; new people get 30 coins, which light it for 30 days. A tile is up for any number of days, and can be taken down. The You page, Help and rules, "Write to us", reports by anybody, a reason when a picture is taken off, link previews | iOS; the wall holds [sample tiles](../tiles/docs/samples.md), few by people |
| [Tasks](../todos/docs/todos.md) (`todos/`) | Live on the web and on mosaic, with focus time and voice memos | Reminders for due tasks |
| [CMS](../cms/docs/cms.md) (`cms/`) | Live: pages, blog, documents of other apps, restricted pages, printing, one editor that saves itself | |
| [Store and wallet](../store/docs/store.md) (`store/`) | Live with coins, vouchers and "Ask for coins", also inside Baldosa; passes and money prices are hidden until after the demo | Payments: Stripe is built, but not connected |
| [Messaging](../messaging/docs/messaging.md) (`messaging/`) | Live: inbox, email in the wall's look, campaigns, "Write to us" with answers from the admin, notifications on mosaic | Other channels |
| [Identity](../identity/docs/identity.md) (`identity/`) | Live: sign-in with Google or a link by email, roles, devices, people delete their own account, no cookies | Passkeys |
| [Admin site](../admin/docs/admin.md) (`admin/`) | Live: one site made of each app's section; "Today" shows what waits for an answer | |
| [Stats](../stats/docs/stats.md) (`stats/`) | What happens on the wall, counted from the bus; "How it's going" for the admin, and how often a person's own tile was opened | Other apps' events |
| [Scribe](../scribe/docs/scribe.md) (`scribe/`) | Live, for people with the role `scribe`: speech near a device becomes text, live and by session, to read and search; the sound of a session is kept if somebody records it, from the next release on | A whole day of listening; who spoke; a report by email |
| [mosaic](../mosaic/docs/platform.md) (`mosaic/`) | Live: updates itself over Wi-Fi; its store has apps in JSON and C, which an admin publishes | An admin section for firmware |
| [BUI](../bui/docs/server-driven-ui.md) (`bui/`) | 1.9 on the web; mosaic draws 1.0, `progress`, `meter` and `transcript`. One look for every web app, dark with gold for what is lit ([design system](../bui/docs/design-system.md)) | iOS |
| [Bus](../bus/docs/bus.md) (`bus/`) | Live: all background work of every app | |

**Releases:** a `v*` tag checks, builds and deploys on GitHub in about ten minutes ([ADR-0052](adr/0052-releases-on-github-from-a-tag.md)).
**Tests:** every Rust crate, `bui/web`, Baldosa's web app and the device's code. The other web apps have only types and lint.

## Known limits

- Not every rate limit is enforced: those for actions and screens in `[limits]`, and one for sign-in, are missing.
- A hidden ad's pictures stay in Cloudflare's cache until they expire.
- The coin ledger keeps its rows under a deleted person's id, and backups keep the first dump of each month for a year.
- An admin cannot cancel a rental with a refund.
- The web client does not enforce `min_client_versions`, and forgets its screen cache when the page is closed.
- mosaic: with two secure connections at once, little internal memory is left (7 KB at the lowest, 2026-12-24).
