# History

What was built when, how it was checked, and what was open **at that time**: a record, not today's state. What exists now is in
[STATUS](STATUS.md), what is pending on the [board](board.md), decisions in the [ADRs](README.md) and the [decision log](decision-log.md). Names and
paths are those of the day (Tasks was Finexito, `tiles` was `baldosa`).

A release adds two to four lines at the top (`/release`). The older sections below are not in strict order.

## The server tidied up, and a backup restored — 2027-01-02

Last night's dump of `baldosa` was fetched from R2 and restored into a throwaway cluster: 145 tables, every app's rows equal to production's, and the bus behind only by what came
after 03:00. The cut-over dumps, the VM's old `baldosa_dev` and the `.env` files from before the native layout are deleted. Six dead deliveries to `tiles.ads-project` (the wording
of messages, which has no owner) were replayed; they and the four that waited behind them are skipped, as they should be. `main` on GitHub refuses force pushes and deletion.
Of the hardening list of 2026-12-05, the scoped R2 tokens, a `deploy` user and the backup alert are left, on the board. The owner tried the live site and the device: everything
that waited for it on the board works.

## Scribe's sessions, and their sound if wanted — 2026-12-31 (v0.1.37)

What Scribe hears is now a session, from start to stop on the device, listed by day and time. "Write it down" keeps the text only; "Write it down and record" keeps the sound too, in the
private bucket, to play on the session's page until it is deleted ([ADR-0074](adr/0074-sessions-and-the-sound-if-wanted.md)). The bus says when a session starts and ends, for a report by email later.
Checked with tests, over HTTP with a stand-in for the recognition, and in Chromium; the firmware compiled and its tests passed. Not checked: the new firmware on a board, real speech, Safari.

## mosaic on its battery — 2026-12-31 (v0.1.36)

With **Always on** the screen dims but never goes off, in every app; before, it only counted while an app asked for it. Without it, a device on its battery that nobody uses for 10 minutes
beeps, asks "Stay on?" and switches itself off a minute later. Always on is now off until somebody switches it on. The home screen shows the battery next to the time, and screenshots have the
screen's real corners, measured from a photo. Tried on the board with a cable and a shortened wait. Not checked: the real ten minutes on the battery, how loud the beep is.

## Scribe: what is said at the desk, as text — 2026-12-31 (v0.1.35)

A new app: mosaic listens at the desk, shows what is said live in English and Persian, and the web has it by day, to read and search. The sound is never kept
([ADR-0073](adr/0073-scribe-keeps-text-never-sound.md)). BUI has a meter and a transcript (1.9), and apps made of JSON follow live values; the device shows Persian. Tried on the board by the owner;
that found that no device could use an app that not everybody has, and that a refused token looked like no network, both fixed. A server killed in mid-speech lost and doubled nothing.
Switched on in production after the release; the server understands 2.3 seconds of speech a second. Not checked: a device listening to production, a whole day of it.

## The new look, slice 5: wide screens and Today — 2026-12-30 (v0.1.34)

On a wide screen the wall has a bar instead of the dock, keys and zoom buttons; a picture can be dropped on it and is framed while its tile shows the result. The admin opens on
"Today": reports, people who ask for coins, messages, what is new and the week ([ADR-0072](adr/0072-admin-screens-lead-to-other-apps.md)). A report shows the picture and no longer who sent it. A code
says what it can cost and copies as a link. Walked in a browser at phone and desktop size, from choosing a picture to its place on the wall, and through every admin page. Not tried: real phones, Safari.

## The new look, slice 4: help and emails — 2026-12-30 (v0.1.33)

People sign in with a link by email as well as with Google ([ADR-0069](adr/0069-sign-in-by-email.md)), change their name and delete their account, which every app then forgets
([ADR-0070](adr/0070-deleting-an-account.md)). "Write to us" works for everybody and is answered in the admin ([ADR-0067](adr/0067-write-to-us-and-messages-to-an-address.md)). Anyone can report a picture; its owner reads
why it was taken down, and its days wait ([ADR-0068](adr/0068-anyone-can-report-and-owners-are-told-why.md)). Help, rules and privacy, emails in the wall's look, and a link to a tile shows its picture in
messages ([ADR-0071](adr/0071-link-previews-from-the-server.md)). Walked in a browser at phone and desktop size, from both sides. That found what the tests had not: messaging refused the sign-in emails,
and an admin had no way to put a picture back once its report was closed. The review found that signing in by email gave an admin's rights, and that
an admin page showed the codes; both are closed. Not tried: real phones, real mail programs, whether the emails arrive.

## The new look, slice 3: your tiles and coins — 2026-12-30 (v0.1.32)

*My tiles* shows each picture with its days as light, and a tile that ends soon stands out. A tile can be lit for any number of days, and be taken down
([ADR-0065](adr/0065-any-number-of-days-and-taking-a-tile-down.md)). The coins screens live inside the wall now, codes have links, and somebody without coins can ask for some:
an admin gets a message, answers, and the person hears back ([ADR-0066](adr/0066-coins-inside-an-app-and-asking-for-them.md)). Walked in a browser at phone and desktop size, from
asking to the coins arriving. The review found that a message to the admin could get stuck and carried what people wrote; it now says only who asked. Not tried: real phones,
whether the emails arrive.

## Stats — 2026-12-30 (v0.1.31)

An app of its own counts what happens on the wall ([ADR-0064](adr/0064-stats-count-from-the-bus.md)): the web app sends its events in batches, each goes on the bus under
the topic of its type, and stats' subscriptions add them up. The admin gets *How it's going* (tiles going up and coming down, people, who stays after the free month, how
much of the wall is lit), and a person sees how often their own tile was opened and its link followed. No event says who. Tried in a browser with a visitor, an owner and
an admin. Switched on after the release: its role on the server, then its configuration.

## The new look, slice 2: the wall and the first tile — 2026-12-30 (v0.1.30)

A visitor finds a free tile, frames a picture, sees it on the wall and names it, and only then signs in; the picture waits on the device meanwhile
([ADR-0063](adr/0063-the-first-tile-starts-on-the-device.md)). The lights go down around the tile that is being decided about. New: a greeting for new visitors
(words from the CMS), a tile's sheet that says until when it is up and offers the tile next door, a dock with *Wall*, *My tiles* and *You*, and BUI 1.6 (squares,
numbers, days as a chart). A tile that goes while somebody signs in leads to the nearest free one. Fixed on the way: the last picture to arrive was not drawn until
the wall moved. Walked in a browser at phone size from the bare wall to the lit tile, on a computer up to the price. Not checked: real phones, Google sign-in in between.

## The new look, slice 1: its colours and pieces — 2026-12-30 (v0.1.29)

The owner's new app design begins with what every screen is made of: new colours, sizes and corners, buttons that show a wait, fields that say what is
optional and count what is left, days as squares, and panels of one width. No flow changed. It reaches every web app at once. Tried in a browser at phone,
tablet and desktop size on Baldosa and the CMS, with sample pieces in BUI's gallery. Not looked at: Tasks, the store and the admin site.

## Sheets and taps as an iPhone does them — 2026-12-29 (v0.1.28)

From the owner's first try on an iPhone. In every app bottom sheets slide, follow the finger, close when pulled down, and keep their header while the
content scrolls beneath it. On the wall a tap zooms in while the tiles are too small to tell apart, a tap beside a sheet closes it, and the wall goes on
under Safari's bars. A link needs no `https://`, and an opened one says `utm_source=baldosa`. Tried in the iOS Simulator (the wall and its sheets) and in
a browser at phone size (the form, Tasks). Not checked: a real iPhone, the installed app, and the sheets with the on-screen keyboard open.

## What the first walk through the picture flow showed — 2026-12-29 (v0.1.27)

The whole flow was walked in the installed app in the iOS Simulator, locally and with the development sign-in. Fixed after it: the fields of *Add your
picture* no longer move while the picture uploads, and a removed picture can be brought back; tiles that are taken but show nothing (no ad, a hidden
one, the days of grace) look taken on the wall; in every app the icon and name lead to all apps. Tried in a browser at phone size. Not checked: these
fixes in the installed app, Google sign-in there, and a picture on the live wall.

## The installed app on an iPhone, and the gateway's order — 2026-12-29 (v0.1.26)

Seen once v0.1.24 was installed in the iOS Simulator, and fixed: a black strip under the wall, a white screen while the app opens, and an install
text that did not match Safari's menus. Tried there with a local build. Not checked: a real iPhone, and Google sign-in inside the installed app, which
does not share Safari's session.

v0.1.24 had broken the gateway for about an hour: with one new line, Caddy sorted `/mosaic/*` before `/mosaic/api/*` and `/todos/api/*` before the
mounts of the CMS and messaging, so mosaic's API and the inbox, pictures and documents of Tasks were cut off. The smoke test accepted the web page it got
from `/mosaic/api/healthz`. Now the rules run in the order written (`route`), `just caddy-check` finds rules that cannot be reached, and an API that
answers with a web page fails the deploy. v0.1.25 has no deploy: its build stopped on that same broken API, and on the limit of an image registry.

## The wall is the front door — 2026-12-29 (v0.1.24)

`baldosa.app` opens the wall, with nothing over it for visitors; every app is at `/apps/`, behind the logo, with *Install the app*. The installed
app opens on the wall and has a page for no connection. A new ad asks for a picture, a title and a link. Ten
[design principles](../bui/docs/design-system.md#principles), and boxes one deep in every app. Installing was checked in Chrome on a computer (no
installability errors); not checked before the release: installed on a real phone, and signing in there with Google.

## A stranger's first tile — 2026-12-28 (v0.1.23)

A new person taps a free tile, signs in, adds a picture, pays 30 welcome coins for 30 days and ends on the wall at their tile
([Coins §6.2](../tiles/docs/coins-and-rentals.md#62-the-first-tile)). Passes and money prices are off show. Every web app, the sign-in pages and
the landing page have one dark and gold look. Fixed on the way: a logging span held across an await made unrelated requests panic, sign-ins among
them; toasts lay over the main button on phones; a new tile took 5 s to show. Walked three times locally at phone size; not checked before the
release: a real iPhone and Google sign-in.

## Sample tiles — 2026-12-25 (v0.1.22)

`baldosa tiles admin samples put|remove` ([Sample tiles](../tiles/docs/samples.md)): the README's wall, 3,736 little posters that form a sunset
from far away, for a new wall that would otherwise be empty. It grows the world to 64 × 64, square by preference and not by rule. Tried in the web app
on local data, then hung in production the same evening: 4 min 44 s on the VM, 7,477 published objects.

## The editor — 2026-12-25

[ADR-0062](adr/0062-one-editor-in-bui.md), [The editor](../bui/docs/editor.md): BUI 1.5 has the island `editor`, and the CMS edits whole pages
in it, with autosave and picture uploads. Released as v0.1.21. Tasks does not use it yet.

## Audit of the whole platform — 2026-12-24 (v0.1.20)

Every app tried as people with each role on the local stack. Fixed: reminders that a rental is about to end were refused by messaging for every tile
with a negative coordinate (the template asked for `x`, `y` ≥ 0), and each refused one held up that person's later messages; a tile that is paid for
but shows no ad was offered for sale on its sheet; an unpaid or failed order said its contents were on their way; identity and tiles listened on every
network interface in development. **After the release:** replay the dead `tiles.messaging.request` deliveries in the Bus section, for rentals that have
not ended yet, and skip the others.

## Moving to `baldosa.app` — 2026-12-24

Released as v0.1.15 ([runbook](../platform/docs/runbooks/baldosa-app.md)): every app, the sign-in and the bucket (`cdn.baldosa.app`) are on
`baldosa.app`, and `ehsandar.dev` answers 404 until the owner's blog, a separate project, is there. Left: the runbook's step 5 (the old
CDN address, Google's old redirect address, the old domain in Resend).

## Production — native layout since 2026-12-05

Live at `https://baldosa.app` (until 2026-12-24 `https://ehsandar.dev`; [Infrastructure](../platform/docs/infrastructure.md), [ADR-0019](adr/0019-native-processes-one-caddy-monorepo.md)):
Cloudflare → tunnel `hetzner` (native cloudflared) → one native Caddy → identity and Baldosa's API as systemd
units (since 2026-12-18 one binary, `baldosa@<app>`), Baldosa's web build and the landing page (`/`) as static directories. No containers. Finexito's
rewrite (Rust server + `@ehsandar/bui` web app at `/todos`, [Finexito](../todos/docs/todos.md)) is in the
repository and deploys with the rest; live since 2026-12-06. One PostgreSQL on the host; Rust services use the Unix socket with `peer` authentication; the
nightly backup is a systemd timer. Verified on 2026-12-05: every public route, the redirects of the old
hostnames, cache headers, release / rollback on the VM, admin commands through `platform run`, and a backup
run up to the upload (the day's keys already existed under the bucket lock).

Still open for a human:

1. **First GitHub deploy of this layout:** push `main` and watch `deploy` (`just deploy`). The VM runs the
   binaries of `b482d28`, taken from that deploy's images.
2. **Backups:** confirm tonight's dumps in `baldosa-backups` (`journalctl -u platform-backup`), then rehearse
   a restore against R2 ([backup & restore](../platform/docs/runbooks/backup-restore.md)).
3. **Scoped R2 tokens:** production uses a shared all-buckets key; create the `baldosa-api` and
   `baldosa-backup` tokens ([server setup §1](../platform/docs/runbooks/server-setup.md)) and swap them into `/etc/baldosa/secrets/tiles.toml`
   and `/etc/platform/backup.env`.
4. **Old secrets:** the previous `.env` files are in `/root/pre-native/` on the VM; delete them once nothing
   is missing.
5. **Hardening:** a `deploy` user instead of `root` for CI; branch protection on `main`; an alert when the
   backup timer fails.
6. **Old hostnames:** delete the DNS records `baldosa.ehsandar.dev` and `baldosa-api.ehsandar.dev` (no longer
   in the tunnel or the gateway).
7. **Roadmap "done when" criteria** that need people: "seeded tiles at 60 fps on the author's phone and laptop"
   (M1) and "ten friends have rented and filled tiles" (M4).

## BUI shared by every app — 2026-12-05

[ADR-0020](adr/0020-shared-bui-react-shadcn-static-web.md): BUI is shared — the protocol crate `bui` and its
contracts (`bui/rust`, `bui/contracts`), the axum plumbing `bui-server` (`bui/server`), and the web package
`@ehsandar/bui` (`bui/web`: shadcn/ui, the renderer, an app shell; `just gallery`). BUI 1.1 adds `menu`,
checkbox rows, row badges and indent; 1.0 clients get fallbacks from the server. Finexito's todo app is
rewritten on it ([Finexito](../todos/docs/todos.md)), and Baldosa's web client moved from Lit to it: the wall is
unchanged, the shell, panel, dock and islands are React. Live since 2026-12-06: Finexito at `/todos`
(its migration created its tables next to the old app's, which are left in place), Baldosa's React client at
`/tiles`.

## CMS and platform roles — 2026-12-06

[ADR-0021](adr/0021-cms-content-service-mounts-and-embeds.md), [ADR-0022](adr/0022-platform-roles.md),
[CMS](../cms/docs/cms.md): the content service `cms/` (server on :8084, web app at `/c/`) with spaces, pages,
posts and fragments, Markdown and BUI blocks, drafts and revisions, and BUI admin screens and actions for
editors. Apps show its pages at `/<app>/pages/…` through a gateway mount (`cms_pages`, Baldosa and Finexito)
and pieces inside their screens with BUI 1.2's `embed` (web renderer done; Baldosa's buy screen and listing
editor embed CMS fragments). The identity service keeps platform roles (`baldosa identity admin grant`), sent to apps as
permissions (since 2026-12-07, [ADR-0023](adr/0023-permissions-per-action.md): every action of every app
needs `<app>.<action id>`, roles are sets of permissions, everyone gets `member`).
Showcase content: `just cms-seed`. Verified locally end to end through the gateway (mounts, embeds, 1.1
fallbacks, roles 401/403/200). Live since 2026-12-06 (at `/cms/` from 2026-12-09, when the CRM was renamed the CMS; at `/c/` since 2026-12-14)
(database `cms` created and added to the nightly backup, showcase content seeded); the admin site's own look
is still to come, and editors need a role granted (`platform run identity admin grant <email> cms.editor`).

## Admin site — 2026-12-09

[ADR-0024](adr/0024-admin-site-assembled-from-app-sections.md), [Admin site](../admin/docs/admin.md): one admin site at
`/admin/` (`admin/web`, `createAdminApp` from `@ehsandar/bui`) assembled at run time from the apps the identity
service registers, each serving its own section with the admin kit (`bui_server::admin`, `GET /v1/admin`).
Sections: Platform (identity at `/auth/admin`: people, suspend/restore/sign out, grant/revoke roles within the
admin's own access, roles, sign-ins, `admin_audit`), Baldosa, the CMS and Finexito (new: usage counts). The
shared shell can mount other apps' routes; a stopped app shows as offline, a removed one disappears. New roles
`platform.admin` and `todos.admin`. Fixed on the way: the gateway's verify cache was re-stamped on every hit,
so role changes from `baldosa identity admin grant` never reached someone using the site continuously.
Verified locally end to end through the gateway (sections per role, mounted routes, search, suspend → sessions
end → restore, audit, an app stopped → offline, the narrow-screen menu). **Live since 2026-12-09**: the deploy of
`9738b67` released `admin-web` to `/srv/www/admin` (`https://ehsandar.dev/admin/` answers) and identity runs its
migration `0005_admin_audit` on start. The owner needs nothing new (`admin` already sees every section); grant
others `platform.admin`, `todos.admin`… as needed.

## Store, wallet and Baldosa passes — 2026-12-12 (built locally, not deployed)

[ADR-0025](adr/0025-store-service-and-grant-events.md), [ADR-0026](adr/0026-platform-wallet.md),
[Store and wallet](../store/docs/store.md), wire contract [../store/docs/store-contract.md](../store/docs/store-contract.md). New service `store/`
(`store/server` on `:8085` public / `:8086` internal, `store/web`, database `store`): plans, products as immutable
JSON revisions with grants validated against the owning app's schema, prices per currency (minor units) or coins,
the dev provider and Stripe Checkout (webhook, reconciler, settlement follow-up), invoices and credit notes,
refunds that revoke grants, coin purchases, the platform coin wallet (ledger, vouchers, holds), the whole flow on
the [bus](../bus/docs/bus.md) with signed, retried deliveries to apps and dead letters, and one **Store** admin section
(Wallet entries inside it). `store seed` loads plans *Baldosa tiles* and *Coins* with `tile-1`, `tiles-3-renew-2`,
`coins-100`, `coins-550`.

Baldosa is the first subscriber (internal listener `:8090`): `tiles.tile_pass` / `tiles.renewal_pass`, "use a
pass" when renting and renewing, passes on the wallet and admin user screens. Its coins run only on the store
wallet (hold → write → capture through the bus, with reconcile and an attention list): Baldosa's own ledger and
vouchers are retired by migration 0025 ([ADR-0028](adr/0028-baldosa-local-ledger-retired.md)), which refuses to
run until a database's ledger was moved with `baldosa tiles admin migrate-ledger` from the release before it
([Platform runbook](../platform/docs/runbooks/platform.md) §7).

Verified locally end to end through the gateway: seed; buy the starter pack with the dev provider (invoice,
both grants applied in Baldosa); buy coins; migrate Baldosa's ledger (317 transfers, every balance matched, a
re-run imported nothing); rent one tile with a pass and one with coins (hold captured on both sides); full refund
with one pass already used (2 of 3 taken back, credit note); coin-order reversal; store ledger check OK. Both
services were reviewed and the findings fixed. Not yet done: real Stripe test-mode run (`stripe listen`), production
deploy (`/etc/baldosa/secrets/store.toml`, database, backups — [Platform runbook](../platform/docs/runbooks/platform.md) §6), legal/tax open questions
in [Store §16](../store/docs/store.md#16-open-questions), the production ledger move (runbook §7, before deploying
migration 0025). The store was deployed to production on 2026-12-12 with payments off (no Stripe keys yet);
voucher redemption there is rate-limited per member and per address.

## Content from the CMS — 2026-12-13

[ADR-0029](adr/0029-cms-templates-and-documents.md), [Templates and documents](../cms/docs/content-templates.md) (§0 lists
what differs from the proposal). The CMS has templates (repo files: `tiles.ad`, `todos.task-body`), people's
documents with generated BUI forms, picture uploads through the shared `media` crate on its bus, an internal API
(`:8087`) and signed events to apps; every app gets a `/content/` mount at the gateway. Baldosa's ads are CMS
documents: the listing editor and Baldosa's upload routes and image worker are gone, a new rental opens the CMS's
ad picker (`rental.attach_ad`), Baldosa projects ads from the bus and renders its own tile pictures from the CMS's
masters, and the tile sheet comes from the CMS (bucket sheet as the fallback). Finexito's task descriptions are
CMS documents, synced both ways on its bus and shown with `embed`. The first deploy needs no hand steps
(`deploy.sh`'s `cms_link_setup`, Baldosa's start-up `warmup.rs`; [deploy runbook](../platform/docs/runbooks/deploy.md)); old
listings, pictures, uploads and descriptions are dropped (fresh start).

Verified locally end to end through the gateway: dev sign-in; picture upload to the CMS (presigned `PUT` to
MinIO, processed on the bus, variants and accent colour); ad created from the generated form; coins granted, tile
bought, the CMS's ad picker, `rental.attach_ad`; the tile picture rendered and the chunk published; the tile sheet
from the CMS signed in and signed out; an edit in the CMS republished the chunk with the new title and colour;
a Finexito description sent to the CMS, embedded on the task screen, and an edit in the CMS projected back. Not
moved yet: Baldosa's publisher outbox onto the bus.

## People before they sign in — 2026-12-14 (built locally, not deployed)

[ADR-0031](adr/0031-people-before-sign-in.md), [Identity §14](../identity/docs/identity.md#14-people-before-they-sign-in-and-events):
step 1 of the proposed messaging service ([ADR-0030](adr/0030-messaging-service.md), [Messaging](../messaging/docs/messaging.md)).
Identity can create a person from an email before they sign in (admin **Add someone**, `baldosa identity admin invite`,
`POST /internal/users` for apps with `create_people`, capped per app per day); their first Google sign-in with
that verified email claims the row and keeps the id. People who never signed in can be erased (admin, CLI, and
automatically after `people.never_signed_in_erase_days`). Identity now runs the bus: `user.created`,
`user.first_sign_in`, `user.suspended`, `user.restored`, `user.erased`, with signed, retried deliveries to
`[subscribers.*]` (none configured yet) and its screens under Platform → Bus. Migration `0006` back-fills
`first_sign_in_at`; the first start creates schema `bus` in the identity database (no hand steps).
Verified: 37 identity tests (internal API, claim on sign-in, caps, erasure and its schedule, the admin's Add
and Erase, signed deliveries with retry and per-person order); `baldosa identity admin invite` / `erase` against the local
database. Next: the messaging service (step 2).

## Messaging core — 2026-12-16 (built locally, not deployed)

Step 2 of [Messaging](../messaging/docs/messaging.md) ([ADR-0030](adr/0030-messaging-service.md), as built in §15a):
`messaging/` (server and `messaging-client`). Message templates as code (`platform.invitation`); wording
from the CMS (`messaging.copy` editor documents in the space `messaging`, `external_ref`, `on_save`, seeded
from `messaging/server/copy/`, every revision kept and checked by `copy-check`); signed requests at
`POST /internal/messages`; `message-plan` (identity's facts, consent, invitation and daily caps, rendering,
the inbox item, one dispatch per channel) and `dispatch-send.email` through the `dev` connector into the
admin's Outbox; the inbox's screens, `inbox.*` actions and unread count at `/v1/mounts/{app}/…`; identity's
`user.*` events at `/internal/identity/events` → `people-sync` (invitations, erasure); admin Overview,
Messages, Templates, Outbox and Bus. Markdown → BUI moved to `bui_server::markdown`. Hosting is development
only (no unit, no production route). Verified: messaging 27 unit and 18 integration tests, the client's 2,
the CMS's tests (editor documents, seeded wording), clippy and `sqlx prepare --check` against the dev
databases. Next: step 3, the inbox in apps.

## Inbox in apps — 2026-12-17 (development gateway only)

Step 3 of [Messaging](../messaging/docs/messaging.md) (§15b): the `messaging_inbox` gateway snippet (imported by
`Caddyfile.dev` for Baldosa, Finexito and the store; production with messaging's deploy), `<app>.inbox.*` in
`member`, and the bell: `createApp({ inbox: true })` in Finexito and the store, an Inbox tab in Baldosa's
dock, both on `UnreadPoller` in `@ehsandar/bui` (interval `limits.messaging.inbox_poll_secs`, sent with the
count; hidden where the count answers `404`). `just dev` runs messaging. Verified: BUI web 124 tests (new
poller and shell tests), Baldosa web 169, messaging's tests, identity's 37, clippy, typecheck and lint of
every web app, `just caddy-check`, and end to end on the local gateway (Invite → first sign-in → the
invitation in the inbox through each app's path, count, item and `inbox.*` actions). Next: step 4, email.

## Email through Resend — 2026-12-17 (built, not switched on in production)

Step 4 of [Messaging](../messaging/docs/messaging.md) (§15c): provider **Resend**, a sender **per app**. The Resend
connector (idempotency key = dispatch id; retries on 429/5xx/401/403), its Svix-signed webhooks at
`/messaging/hooks/resend` → `provider.event` → `dispatch-status` (delivered, bounced, complained, failed,
suppressed; events kept 90 days), suppressions (migration 0003; checked at plan and send time, for every
category; admin Suppressions with search by address and lift with a note), unsubscribe links in every
non-transactional email (footer, text, `List-Unsubscribe` + one-click; signed tokens, a page at
`/messaging/u/…`), the inbox's Email preferences sheet (`inbox.preferences.save`), staging `allow_only`.
Production pieces are in Git but off: `baldosa@messaging.service`, the gateway's inbox mounts, `/messaging/api`,
`/messaging/hooks/*`, `/messaging/u/*`, `deploy.sh messaging-api` / `messaging-link`, `deploy.yml` (checks and
builds always, releases once `vars.MESSAGING_ENABLED` is true), backups and `setup-host.sh`. Verified:
messaging 36 unit and 22 integration tests (Svix's published signature example, Resend's request and refusal
shapes, webhooks end to end against the dev database), clippy, `sqlx prepare --check`, both Caddyfiles
validated with Caddy 2.10. Not verified: a real send (no Resend account yet) and the deploy itself. To switch
it on: [Platform runbook §7](../platform/docs/runbooks/platform.md#7-one-off-messagings-first-deploy-email-through-resend).

## First real messages — 2026-12-17 (built, not switched on in production)

Step 5 of [Messaging](../messaging/docs/messaging.md) (§15d). **`tiles.rental-expiring`**: Baldosa's bus schedule
`rentals-remind` reminds each renter once per paid-period end, a day before it
(`limits.rentals.expiry_reminder_secs`; `rentals.reminded_until`, migration 0027; a renewal re-arms it).
**`store.receipt`**: the store's `receipt` subscription on `order.paid`, for money and coin orders. Both apps
publish `messaging.send` in the transaction that warrants it and post it with `messaging-client`'s
`deliver.messaging`; their `[messaging]` link (`tiles.messaging.secret`, `store.messaging.secret`;
messaging's new `[apps.store]`) is filled in by `deploy.sh messaging-link`. **`platform.invitation`** is
unchanged. The three templates are frozen in `templates/.released/`. Verified: messaging 37 unit and its
integration tests, Baldosa's whole suite (new: the reminder rules, the schedule on the bus), the store's
whole suite (a coin order's receipt request), the CMS seed tests, clippy and refreshed sqlx caches for
Baldosa and the store. Not verified: a real send, and the deploy. During the build the VM's disk filled
(cargo `target/` directories, ~12 GB) and the production store database refused two writes at
14:07:41 UTC; the build directories were deleted at once. Build one app at a time on the VM and delete its
`target/` afterwards.

## Campaigns — 2026-12-18 (built, not deployed)

Step 6 of [Messaging](../messaging/docs/messaging.md) (§15e): an admin sends one template to many people from the admin's
**Campaigns** (compose, preview with its parameters, send me a test marked `[test]`, start, schedule, pause,
resume, cancel). Audiences: pasted ids (up to `campaign_ids_max`, 1,000), a role, everyone, or imported people
who never signed in (invitations); identity's `GET /internal/users` gained `origin`, and messaging may list
people. The fan-out is one `campaign.page` bus delivery per `campaign_batch_size` people from a cursor, so
it resumes after a crash or a pause; messages are paced at `[channels.email] bulk_per_second` and sent by
`dispatch-send.email.bulk`. New templates `platform.notice` (service) and `platform.news` (marketing).
Migration 0004. Verified: messaging's 41 unit tests and all its integration tests (7 new for campaigns),
identity's 37, the CMS's, clippy, `sqlx prepare` for messaging and identity, an offline build of `baldosa`.
Not verified: a campaign end to end in the admin site's browser UI, and a real send.

## One binary — 2026-12-18

[ADR-0033](adr/0033-one-binary.md), [Apps](../kit/docs/app-template.md). Every server app is a library crate implementing
`kit::App` (config, start, serve, consume, its own commands), compiled into one binary `baldosa`
(`cli/`): `baldosa serve [app…] [--http] [--bus]`, `baldosa check [app…]`, `baldosa <app> <command>`.
One Cargo workspace at the root (one `Cargo.lock`, toolchain, `target/`). One configuration tree: each app's
compiled-in defaults, then `--config` files (later wins; `config/dev.toml` locally,
`/etc/baldosa/production.toml` plus `/etc/baldosa/secrets/<app>.toml` in production), then
`BALDOSA_<APP>__…`; logging is the process's. Baldosa's code is now `tiles` (`tiles/core`, `tiles/server`;
since ADR-0038 its URLs, ids and permissions are `tiles` too), and so are its database, role and OS user. Production
runs one `baldosa@<app>` unit per app; CI is one `rust.yml` for the workspace.

## One database and one bus — 2026-12-18, in production since 2026-12-19

[ADR-0034](adr/0034-one-database-schema-per-app.md). Every app has its schema in one database (`baldosa`;
`baldosa_dev` in development) and its SQL stays unqualified (`kit::db`). The bus is one, in schema `bus`:
topics are `<app>.<event>` and only that app publishes them (`bus::Publisher` refuses others), and
subscriptions and schedules are `<app>.<name>`. Cross-app events are subscriptions, not signed HTTP: the
store's grants (`store.grant.*`, answered on `<app>.grant.result`), identity's `identity.user.*`, the CMS's
`cms.document.*`, and message requests (`<app>.messaging.request`). Gone: every `deliver.*` subscription,
`/internal/*/events` and their relays, messaging's `POST /internal/messages`, Finexito's internal listener,
and their secrets and settings (deploy.sh removes them from production's secrets files). Bus history is not
carried over. The `bus` app (`baldosa serve bus`) serves the one Bus admin section and runs the upkeep
(step 4). Production moved over on 2026-12-19 (step 5, [platform runbook §9](../platform/docs/runbooks/platform.md#9-one-off-one-database-the-adr-0034-cut-over)):
it runs on `baldosa` alone and backs it up alone; the per-app databases of the old layout are dropped,
in production and in development. The restore from R2 was rehearsed on 2027-01-02, and the cut-over dumps are deleted.

## Restricted CMS pages and a print layout — 2026-12-19

Deployed: restricted pages in release `5cc2182`, the print layout in release `a1eeb00` (2026-12-20).


[ADR-0035](adr/0035-shared-pages-and-print-layout.md), [Shared pages and print layout](../cms/docs/shared-pages-and-print.md) §1.
A CMS page or post can be `restricted`: shown only to editors and the people it is shared with (401 signed
out, 404 to others, `no-store`, never on the blog). Editors share by email from the page's **People**
screen; the CMS finds or creates the person through identity's `POST /internal/users` (identity's
`[apps.cms]` now has `create_people`; the secret is filled by `deploy.sh config`), stores their user id
(`page_shares`, migration `0005`) and publishes `cms.page.shared`. `identity.user.erased` removes their
shares. Tests: `cms/server/tests/sharing.rs`.

Print layout (§2): **BUI 1.3** adds the screen's `document` (A4; `look` `screen` or `paper`; `file_name`),
the `print` action, `hstack.wrap` and the `print` icon; `@ehsandar/bui` prints only a document's body
(no shell, light colours, A4 margins) and draws `look: paper` as the sheet on screen. The CMS stores a
page's `layout` with its draft and revisions (migration `0006`, set in the Details sheet) and adds two
blocks, `entry` and `tags`, for a résumé. Tests: `pages_print_as_a4_documents` in `cms/server/tests/api.rs`,
the 1.3 fixtures and Vitest, and `just print-check` (the web shell printed to PDF in headless Chrome,
part of `just ci`). Left: the résumé itself (step 4).

## Local development database — 2026-12-19

[ADR-0036](adr/0036-local-dev-database-in-docker.md), [local development](runbooks/local-development.md).
`baldosa_dev` now runs in the `postgres` container of the dev compose stack (127.0.0.1:55432), built by
`platform-db.sh` like every other environment; every development default points there. New recipes:
`just setup`, `db-up`, `db-roles`, `db-psql`, `db-recreate`, `dev-user`; `.claude/launch.json` for the desktop
app's preview. The VM's old `baldosa_dev` is retired, not yet dropped.

## One process in production — 2026-12-20 (built, not switched over)

[ADR-0040](adr/0040-one-process-in-production.md), [One process](../platform/docs/runbooks/one-process.md).
Production runs every app in one unit, `baldosa.service` (`baldosa serve`, the apps in `[serve] apps` of
`platform/config/production.toml`), as the OS user `baldosa`. Each app still logs in as its own role
through the peer map `baldosa` (`platform/postgres/peer-map.sh`, `pg_ident.conf`). Secrets are in one file,
`/etc/baldosa/secrets.toml`. Listeners and Caddy are unchanged. `baldosa check` now defaults to the served
apps. `deploy.sh` restarts one unit and checks each served app through the gateway (stopping at the first
failure), and runs `run` as `baldosa`. It also has the one-off commands `one-process` and
`one-process-rollback`. `release.sh` no longer takes `STORE_ENABLED` / `MESSAGING_ENABLED`, and
`baldosa@.service` is gone from Git. Verified: `just check`, `just test` (701), `bash -n`, the peer map
against a throwaway PostgreSQL 17 (`baldosa` may log in as each app role and as nothing else; per-app
users still log in as their own role), `deploy.sh` against stubbed systemd in Ubuntu 24.04 (config,
install-only release, switch, release, failed release, bad config, rollback, switch rollback,
messaging-link), the production configuration with `baldosa check`, and every app served by one local
process through the gateway. Not done: shellcheck (not installed), and the VM switch-over (the owner's).

## mosaic: firmware updates over the internet — started 2026-12-24

[ADR-0051](adr/0051-mosaic-firmware-updates.md), [how it works](../mosaic/docs/system.md#updates-of-the-system). Built: the device's base. The system is signed and has a
version number, `update URL` on the console replaces it over Wi-Fi, and a system that does not prove itself is undone. Verified on
the real device: a good update, one that crashes at the start, a foreign signature, a download that breaks off, a reset
during a download. The server keeps the versions and publishes them to the bucket ([firmware](../mosaic/docs/firmware.md)), and a release builds
and publishes a new one when the device's code has changed. Released as `v0.1.6`, the first
release on GitHub again ([ADR-0052](adr/0052-releases-on-github-from-a-tag.md)); firmware 19 is offered in production. Next: the device looking for updates itself, the
admin section.

## mosaic: apps as BUI packages, and the app store — 2026-12-24 (live)

[ADR-0050](adr/0050-mosaic-apps-are-bui-packages.md), [Apps](../mosaic/docs/apps.md). The launcher, settings, store, Timer and
Counter are JSON packages; the device fetches newer ones from the bucket by ETag, reaches the system through `system.*`
actions with permissions, and follows the installs kept on the server. Every change is a bus event. Verified on the real
device against the local server: pairing from the store, install, update of an app and of the launcher without flashing,
deleting offline, falling back from a crashing launcher, all shared BUI fixtures. Released as `122b70f`, then the
bucket was switched on ([runbook](../platform/docs/runbooks/mosaic-apps.md)); the owner's device uses the store in production. Watch: with
HTTPS to the server and the bucket at once, the device had only 7 KB of internal RAM left at the lowest. Next: Finexito on the device; review and signatures before other
people publish.

## Finexito is called Tasks — 2026-12-24 (released as v0.1.19)

A new label everywhere people read it: the web app, admin, landing page, sign-in, email, the CMS's space and the app on the device (version 3). The code name stays `todos`, and the id in mosaic's store `finexito`
([decision log](decision-log.md)). Tasks 3 is in the store, and the CMS's home page, first blog post and invitation say Tasks.

## Finexito on the desk — 2026-12-24 (released as v0.1.11)

[ADR-0059](adr/0059-devices-in-other-apps.md), [Finexito §8](../todos/docs/todos.md#8-on-a-device). Tasks have a day, a Today page, time spent by day and voice memos (BUI has an `audio` island). mosaic has a C app for them: today's
tasks, all tasks by project, priority, day, labels, a focus timer per task that starts by turning the device, memos by holding `+`, all without a network too. Tested on the board against the local servers, with the
website next to it. **Not checked:** holding the real `+` button, and speech in a memo. Next, when wanted: notifications for tasks that are due.

## mosaic: a clock that sets itself — 2026-12-24 (released as v0.1.10)

[ADR-0058](adr/0058-the-clock-sets-itself.md), [Time](../mosaic/docs/time.md). UTC from the platform's answers, the time zone from the country, summer time on the device, a choice where a country has several zones. All
clock changes from 2028 to 2033 are tested against the time zone database, and the board was tested with a stand-in server in the UK and the USA, in winter, in summer and while the clocks change. The country arrives only once the server is released.

## mosaic: Wi-Fi on the device — 2026-12-24 (released as v0.1.10)

[ADR-0057](adr/0057-wifi-is-set-up-on-the-device.md), [Wi-Fi](../mosaic/docs/wifi.md). Networks nearby, a keyboard for the password, clear messages, and lines on the home screen for what is still to be set up. Tested on
the board from no networks to connected, over USB. **Not checked:** typing with a finger; the lines for the time and the account (the board has both).

## mosaic: a framework for apps in C — 2026-12-24 (released as v0.1.9)

[ADR-0056](adr/0056-apps-with-logic-are-written-in-c.md), [modules](../mosaic/docs/modules.md). Built: events (turned, shaken, face down, loud, power, network, screen), tilt for games, noise level,
melodies, buttons, files in the device and on the SD card, alarms, screens in JSON for C apps, signatures for C apps, and a picture that turns with the device (Settings, Turn picture). Pomodoro is written in C again, with JSON screens; turning the device starts it. The store still has its last JSON version. Tested on the board, turning only by command. **Not checked:** turning
and shaking by hand, whether the picture turns the right way, the SD card (none was inserted). One contract lists what JSON and C apps can use, held to `box.h` by a test ([the SDK](../mosaic/docs/sdk.md)). Battleship shows it all: JSON menus, a game in C at about 50 pictures a second, steered by tilting (checked over USB, not by hand). Planned, not wanted for now: C apps in the store, files that sync.

## mosaic: boot sequence and automatic firmware updates — 2026-12-24 (released as v0.1.8)

[ADR-0055](adr/0055-boot-sequences.md), [boot](../mosaic/docs/boot.md). The device joins Wi-Fi behind the splash screen, reports its start, updates its apps, and downloads new firmware, which it offers to restart into. Packages may have a `boot`
with `sync` and `async` steps. The server knows when devices are on (`baldosa mosaic devices`). Tested on the board with a good and a crashing version. Devices need this firmware over USB once; from then on they update themselves.

## mosaic: notifications, buttons, every app a package — 2026-12-24 (released as v0.1.7)

[ADR-0053](adr/0053-notifications-on-the-device.md), [ADR-0054](adr/0054-named-actions-and-buttons-in-packages.md). Notifications reach devices by polling, from messaging
(channel `device`, campaigns with `mosaic.notice`) or `baldosa mosaic notify`, now or later, and open an app at a route. Packages have named actions, a timer of
their own and the buttons on the case. Pomodoro is a package; a new device shows only Settings and the store. BUI 1.4 has `progress`. Checked on the board against a local
server. **Not checked:** how the sounds sound, and the real buttons (they were pressed over USB). The wording of `mosaic.notice` is in production.

## mosaic — 2026-12-24 (live)

[ADR-0047](adr/0047-mosaic-lives-in-this-repository.md) to [ADR-0049](adr/0049-device-sign-in.md),
[mosaic on the platform](../mosaic/docs/platform.md). The device's firmware moved here from its own repository and draws
BUI 1.0 screens (over USB for now). Its backend `mosaic/server` and website `/mosaic/` pair a device with one person at a
time, from both sides; identity opens the devices' sessions (`device_sessions`). Released as `21b8e24`, then switched on
with `just deploy-config` ([runbook](../platform/docs/runbooks/mosaic.md)). Verified: `just ci`, every app healthy through the
public address, and a real device registered with production. Next: platform apps on the device.

## mosaic: every kind of app in the store, published by an admin — 2026-12-24 (released as v0.1.14)

[ADR-0060](adr/0060-mosaic-app-versions-published-by-an-admin.md), [apps §6 to §8](../mosaic/docs/apps.md#8-versions-and-publishing). The server keeps every version of every app, in JSON and in C; releases upload them, and
an admin publishes one on the admin site. The website installs and deletes apps, and the device follows within its poll. Checked on the board against a local server: a C app published, installed from the website,
updated, taken back to the version before, deleted on the website while it was open, and deleted offline against a new install on the website (the device won). The release uploaded
every app and offered firmware 28; the one before, v0.1.13, failed while building and deployed nothing. Pomodoro 10, Tasks 3 and Battleship 2 are in the store.

## Baldosa v1 on the web (M0 to M4) — 2026-12-01

Quality bar at the end of that build:

| Check | Result |
|---|---|
| `just check` (fmt, clippy `-D warnings`, `sqlx prepare --check`, contracts diff, web typecheck + ESLint + Prettier) | green |
| `just test` — Rust (unit + `sqlx::test` integration against Postgres, MinIO integration) | 429 passed, 0 failed, 0 ignored |
| `just test` — web (Vitest) | 357 passed |
| Grid vectors (`tiles/contracts/grid_vectors.json`, 1 189 cases) | pass bit-exactly in Rust and TypeScript |
| BUI fixtures (`tiles/contracts/bui-fixtures/`, 70 documents) | pass in the server (schema + round trip) and the web renderer |
| Frame time, seeded 64 × 64 world, live API + MinIO, headless Chrome (Apple A18 Pro, ANGLE Metal), 2880 × 1800 at DPR 2, 600-frame pan/zoom across LOD 1–3 | **3.1 ms mean, 3.7 ms p95**, rAF steady at 16.67 ms (60 fps). Earlier runs: 3.5–3.8 ms mean, 6.4–7.6 ms p95. Synthetic 256 × 256 world: 2.8–4.4 ms mean, 4.6–5.1 ms p95. |
| End-to-end in headless Chrome against the real local stack | dev sign-in → `/rent/x/y` → pay (ledger debited) → listing editor → upload + square crop → presigned `PUT` to MinIO → image worker (variants + accent) → save → tile appears on the wall with its published tile sheet |

### What was done, per milestone

#### M0 · Foundations — done
- Rust workspace `tiles/server/` (`tiles-core` pure domain, `baldosa-ui` BUI protocol, `baldosa-api` binary `baldosa`),
  layered config (`tiles/server/config/default.toml` + `BALDOSA_*` env), every cap in `[limits]`, `/healthz`, `/readyz`,
  `/v1/config`, tracing, embedded migrations, production config guard (`environment = "production"` refuses dev
  auth, dev keys, `http://`/localhost URLs).
- `tiles/contracts/` generated from the server (`just gen`, CI diff check): `openapi.json`, `bui.schema.json`,
  `bui-fixtures/`, `grid_vectors.json`, `public/*.schema.json`.
- Web skeleton: TypeScript strict + Vite + Lit + hand-written WebGL2.
- `tiles/infra/docker-compose.dev.yml` (Postgres 17 + MinIO with `baldosa-public`/`baldosa-private`), `justfile`.
- CI workflows: `.github/workflows/server.yml`, `web.yml` (never run on GitHub — no remote).

#### M1 · Read-only wall — done locally; deploy prepared, not executed
- Grid maths in `tiles-core::grid` + TS twin, shared vectors (wrap, chunks, visible chunks, hit test, zoom,
  LOD with hysteresis, re-centring, deep links).
- `world`, `chunks`, `listings`, `images` tables; publisher with `publish_jobs` outbox (`SKIP LOCKED`, back-off,
  objects before references, `world.json` last, immutable keys never rewritten, advisory lock on `world.json`);
  `baldosa tiles admin publish --all | --restore-missing | --status`; `just seed` (64 × 64 world, 9 users, 300 listings).
- WebGL2 renderer: instanced quads, per-LOD texture-array atlases, LRU caches, pan/pinch/wheel/inertia,
  rubber-band zoom limits, seamless wrapping, deep links `/@x,y`, render-on-dirty.
- Production `infra/docker-compose.yml`, `tiles/server/Dockerfile` (non-root, read-only FS), Cloudflare Tunnel config,
  backup container (nightly `pg_dump`, retention), deploy workflow; **restore rehearsed locally**
  (`just backup-rehearse`).

#### M2 · BUI core + sign-in — done
- BUI 1.0: 29 components, 11 actions, 4 `ActionResult` statuses, 5 islands, capability negotiation, validation
  (URL allow-lists enforced in all builds), fallback rules, 70 conformance fixtures.
- `/v1/ui/screens/*`, `/v1/ui/actions/*`, `/v1/ui/theme` (ETag, `Vary`); generic idempotent actions.
- Auth: real Google ID-token verification (RS256, JWKS cache, `aud`/`iss`/`exp`, `email_verified`,
  **server-issued single-use nonce**), dev sign-in `POST /v1/auth/dev` only when `[tiles] dev_auth` is on, opaque
  hashed sessions (`__Host-` cookie in production, bearer for native), CSRF via `X-Baldosa-Client`, admin role
  from `auth.admin_emails` re-checked on every request (since replaced: admins are the platform permission
  `tiles.admin.*`, and no app keeps a users table, ADR-0037).
- Web: Lit BUI renderer, side panel ≥ 900 px / bottom sheet, History API routing, `/dev/gallery`, tile sheet
  (pre-built public screen from the bucket + per-user actions from the API), sign-in island.

#### M3 · Coins — done
- Double-entry ledger with invariants enforced in Postgres ([ADR-0013](adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md)):
  zero-sum transfers, no negative member balances, trigger-maintained balances, append-only history, postings
  only in their transfer's own transaction.
- Vouchers (single use per member, max redemptions, expiry, disable), per-user and per-IP redeem limits,
  welcome bonus (config, off by default), audit log.
- Screens `/wallet`, `/admin`, `/admin/users`, `/admin/vouchers`, `/admin/audit`; admin CLI (`grant`,
  `voucher create|list|disable`, `user show|suspend|reactivate`, `check-ledger`); `pricing` in `/v1/config`.
- **2026-12-12:** Baldosa's ledger, vouchers, their screens and CLI were retired for the platform wallet
  ([ADR-0028](adr/0028-baldosa-local-ledger-retired.md)); see "Store, wallet and Baldosa passes" below.

#### M4 · Rentals & listings — done (v1 web)
- Rentals with an `EXCLUDE` overlap constraint covering the 3-day grace window, rent/renew paid through the
  ledger in one transaction (race loser is never charged), active-rental and paid-ahead caps, sweeper
  (`active → grace → expired`, one global lock order), `baldosa tiles admin sweep`.
- Listings editor (`/listing/edit`), `/me/tiles`, `/rent/{x}/{y}`, reports (`/report/{id}`, `/admin/reports`),
  moderation (hide/unhide/resolve), `/admin/world` growth; seed pays for real rentals.
- Media: presigned `PUT` straight to the private bucket, `complete` re-checks size (HEAD) and magic bytes,
  image worker with bounded reads, decompression-bomb limits, EXIF orientation, square crop, WebP variants
  64/256/1024, OKLab accent colour, claim fence, retries; re-crop; withdraw/purge on moderation; cleanup of
  abandoned uploads, unused images and superseded documents (never anything the live `world.json` reaches).
- Web islands: `image_upload` (picker, drag/drop/paste, accessible square-crop dialog, XHR upload with
  progress/cancel/retry), `colour_picker`, live `tile_preview`; grid refreshes immediately from `published`.
