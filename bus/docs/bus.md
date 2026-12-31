# Bus (pub/sub, retries, schedules on PostgreSQL)

> **Status: built (2026-12-12); one bus for every app, with one admin section and one upkeep in the
> `bus` app, since 2026-12-18.** Decisions:
> [ADR-0027](../../docs/adr/0027-postgres-bus.md), [ADR-0034](../../docs/adr/0034-one-database-schema-per-app.md)
> (one database, one bus). Crate `bus/`; its users and their topics are in §7.

**Summary.** `bus` is a small shared Rust crate (`bus/`, like `bui-server`) that gives any app on the
platform **one** message bus, schema `bus` of the shared database (`baldosa`; `baldosa_dev` in
development): an app publishes a message to one of its own topics, the bus fans it out to every
subscription of every app whose pattern matches, runs each subscription's handler with retries and
back-off, dead-letters what keeps failing, and fires scheduled or delayed messages on a **one-second
beat**. Talking to another app is subscribing to its topics; there are no HTTP callbacks between apps
(a question that needs its answer now is internal HTTP, [ADR-0044](../../docs/adr/0044-http-to-ask-bus-to-tell.md)). Every message, delivery and attempt
is kept for a while, so "what happened to order X" is a query or an admin screen, not a log search. It knows
nothing about stores, coins or tiles: topics and payloads are strings and JSON. No new dependencies: `sqlx`,
`tokio`, `serde`, `serde_json`, `uuid`, `time`, `thiserror`, `tracing` (and `bui` for the admin screens),
which every app already has; no broker process.

---

## 1. Ideas

| Term | Meaning |
|---|---|
| **App** | Who owns a topic, subscription or schedule: `identity`, `tiles`, `todos`, `cms`, `store`, `messaging`, `mosaic`, `stats` |
| **Topic** | `<app>.<event>`, dotted: `store.order.paid`, `store.grant.issued`, `identity.user.created`. Only `<app>` publishes it |
| **Message** | `topic`, JSON `payload`, optional `key` (ordering), `dedup_key`, `correlation_id`, `causation_id`, `available_at` |
| **Subscription** | `<app>.<name>`: an app's consumer of a topic pattern (any app's: `store.grant.*`, `*.grant.result`), with its retry policy. Each gets its own copy (fan-out) |
| **Delivery** | One message for one subscription: `pending → running → done / failed → … → dead`, or `skipped` (by its handler, an admin, or a later message that **supersedes** it: same topic and key, published with `.supersede()`, while it was still `pending`) |
| **Attempt** | One run of a handler for a delivery: start, end, outcome, error or result. The history |
| **Schedule** | `<app>.<name>`: one of the app's topics published every N seconds, or once at a time; driven by the beat |

```mermaid
flowchart LR
    P[publish in the caller's transaction] --> M[(bus.messages)]
    M -->|fan-out at commit| D[(bus.deliveries<br/>one per matching subscription)]
    B[beat · every 1 s] -->|due schedules| M
    B -->|wake| W[workers]
    N[LISTEN bus] -->|wake| W
    W -->|claim SKIP LOCKED| D
    W --> H{handler}
    H -->|Ok result| done[done]
    H -->|Retry / error| back[failed · next_attempt_at = back-off]
    back -->|attempts exhausted| dead[dead · admin replays]
    W --> A[(bus.attempts)]
```

## 2. API (Rust)

```rust
// Publishing: in the caller's own transaction, so the message exists iff the change committed. A
// `Publisher` belongs to one app and holds the `[limits.bus]` caps: `bus.publisher()`, or
// `Publisher::new("store", limits)` before the bus is built. Keep one in the app's state. A topic of
// another app is refused (`Error::NotOwner`); dedup keys are prefixed `"<app>:"`, so apps never collide.
publisher.publish(&mut *tx, Message::new("store.order.paid", json!({ "order_id": id }))
    .key(user_id.to_string())          // deliveries with the same key run in order, per subscription
    .dedup(format!("order.paid:{id}")) // a second publish with the same dedup key is a no-op
    .correlation(id)                   // ties a whole chain together (the order)
    .caused_by(&incoming)              // the message being handled, if any
    .delay(Duration::from_secs(30))    // or .at(when): delayed / scheduled
    .supersede())                      // latest wins: skips this topic's waiting deliveries of the same key
    .await?;

// Subscribing: at start-up, in code (after `bus::migrate(&pool)`). Names get the app's prefix
// (`store.fulfil`); patterns may name any app's topics.
let bus = Bus::builder(pool, "store", config.bus, config.limits.bus)
    .state(Arc::new(config.clone()))                             // handlers: ctx.state::<Arc<Config>>()
    .subscribe("fulfil", "store.order.paid", fulfil::handle)     // local, transactional
    .subscribe("wallet", "store.grant.*", wallet::apply_coins)   // filters on payload itself
    .subscribe_with("lines", "*.grant.result", flow::on_grant_result,
        Retry::exponential(Duration::from_secs(5), Duration::from_secs(3600)).max_attempts(30))
    .schedule("reconcile-stripe", "store.stripe.reconcile", Every::secs(300))
    .build().await?;
tokio::spawn(bus.run(shutdown));                                 // a watch::Receiver<bool>
```

A handler gets the delivery and an **open transaction**:

```rust
async fn handle(ctx: &mut Ctx, msg: &Delivered) -> Result<Outcome, HandlerError>;
// ctx.tx()       the transaction (committed with the delivery's `done`); the app's role and schema
// ctx.publish(m) publishes in it (one of the app's own topics), caused by and correlated with `msg`
// msg.topic      which topic it was: `*.grant.result` handlers read the answering app from it
// ctx.pool()     for work that runs its own (idempotent) transactions
// ctx.state::<T>()  what the app registered with `.state(…)`
// msg.payload_as::<T>()  a payload that does not parse is Fatal
// Outcome::Done(Option<Value>)   result kept on the delivery (shown in admin)
// Outcome::Skip(reason)          not for me (e.g. grant type of another app)
// HandlerError::Retry(reason)    try again after back-off (also any Err that is not Fatal)
// HandlerError::Fatal(reason)    dead at once, no more attempts
```

- **Local handlers are exactly-once in effect.** The worker marks the delivery `done` in the *same*
  transaction the handler wrote in (`ctx.tx()`), and messages the handler publishes go into that transaction
  too. A crash rolls everything back and the delivery runs again. Coins can therefore move inside a handler
  and stay a database transaction.
- **Remote handlers** (HTTP to an outside service: Stripe, Resend, the CMS's media) are at least once: the
  call happens before the commit. They must send an idempotency key (the delivery id or a business id) and
  the receiver must honour it. Between apps there are none: the other app subscribes instead.
- Handlers are plain async functions; no trait objects to implement, no macros. Each runs in its own task:
  a panic or a run past `handler_timeout_secs` is a retry (attempt outcome `panic` / `timeout`).
- `Bus::drain()` (handle what is due now, once each) and `Bus::beat_once()` run the same code by hand, for
  tests and tools.

## 3. Behaviour

- **Ownership.** A topic's first segment is its app (`bus.messages.app`, generated); only that app's
  `Publisher` and schedules may use it. Subscriptions and schedules carry their `app` and are named
  `<app>.<name>`; the database checks both. An app's start-up retires only its own subscriptions and code
  schedules that are gone, and its workers claim only its own subscriptions' deliveries.
- **Fan-out at publish.** `publish` inserts the message and one delivery per subscription, of any app,
  whose pattern matches (`*` matches one segment, `#` the rest; `bus::topic_matches`). Subscriptions are rows (`bus.subscriptions`) upserted
  from code at start-up, so a message published while a consumer is being deployed still gets its delivery.
  A subscription removed from code is marked `retired`; its pending deliveries stay visible until purged.
- **Claiming.** Workers (`bus.workers`, default 4) take due deliveries with
  `FOR UPDATE SKIP LOCKED`, set `running` and a lease (`locked_until`). A worker that dies leaves an expired
  lease; the bus app's upkeep puts such deliveries back to `failed` with "lease expired" as the attempt's
  error.
- **Ordering by key** (optional): a delivery is not claimed while an earlier delivery with the same
  `(subscription, key)` is not finished (`done`, `skipped` or `dead`). A dead one blocks its key until it is
  replayed or skipped by the admin, which is the point: nothing for that user happens out of order.
- **Back-off**: `min(max, base × 2^(attempt−1))` ± 20 % jitter; per subscription; defaults in config.
- **Wake-ups**: an `AFTER INSERT` trigger does `pg_notify('bus', topic)`; workers `LISTEN` through `sqlx`'s
  `PgListener`. The beat covers missed notifications, delays and retries.
- **The beat** (one task per app's bus; each beat is one transaction holding
  `pg_try_advisory_xact_lock(hashtext('bus.beat.<app>'))`, so one process leads per app when several run):
  every second it (1) publishes the app's due schedules and moves `next_run_at`, (2) wakes this process's
  workers if any of its deliveries is due.
- **The upkeep** (`bus::Upkeep`, run once for the whole bus by the `bus` app, `baldosa serve bus`; each run
  one transaction holding `pg_try_advisory_xact_lock(hashtext('bus.upkeep'))`): every `[bus.upkeep]
  beat_ms` it releases expired leases (anyone's); every `prune_every_secs` it prunes old rows (below).
  While the bus app is stopped, a crashed worker's delivery stays `running` and nothing is pruned;
  everything else goes on. `baldosa bus upkeep` runs it once by hand.
- **Lost work stays exactly once.** A worker marks a delivery done only if it is still `running` with the
  attempt it claimed; if the upkeep took it back meanwhile (lease expired), the handler's transaction is
  rolled back instead.
- **Schedules**: `Every::secs(n)` or `Once::at(t)`, defined in code or created at run time (e.g. "expire this
  hold at 12:03" — though that is simpler as a delayed message). A schedule run is a normal message with
  `dedup_key = schedule:<name>:<due time>`, so two leaders can never fire the same tick twice. No cron syntax
  (no parser dependency); a schedule that must run "daily at 03:00" uses `Once::at` and reschedules itself.
- **Retention**: `done` and `skipped` deliveries and their messages are kept `[bus.upkeep] retention_days`
  (the bus app's; default 30), `dead` ones until handled, then the same; the admin log as long. Attempts go with their delivery. Business records (orders,
  ledger) never depend on the bus's history; it is for seeing and debugging.

## 4. Seeing what happens

Everything is in schema `bus` of the one database, so `psql` works (filter on `app` for one app's part):

```sql
SELECT * FROM bus.timeline WHERE correlation_id = '0193…';   -- a view: messages, deliveries, attempts in order
```

The **Bus section** of the admin site is served by the `bus` app (crate `bus/server`, package `bus-app`;
`baldosa serve bus`, port 8091, `/bus/api` through the gateway; ADR-0034): one section for every app's
part of the bus, built from `bus::admin` (BUI, feature `admin`) on `bus::inspect` and `bus::ops`. It
connects as the bus's role, which owns schema `bus`, and has no tables of its own. Screens need
`bus.admin.view`; each action `bus.<action id>` (`bus.admin.bus.replay`…); the role `bus.admin` grants
`bus.admin.*`, and `admin` has it through `*`. No app has bus screens of its own any more.

**By app.** Every list can be narrowed to one app: a **message** belongs to the app that published it
(`bus.messages.app`, the topic's first segment); a **delivery**, **subscription** or **schedule** to the
app it runs in (`subscriptions.app`, `schedules.app`). So "tiles' messages" are what Baldosa published,
and "tiles' deliveries" are what Baldosa handled, whoever published it. A **timeline** is never narrowed:
one correlation id is one story across apps.

| Route (in the section) | Screen |
|---|---|
| `/admin?app` | Subscriptions with waiting / retrying / dead counts, "retry all dead", recent topics, the apps to narrow to |
| `/admin/messages?app&topic&key&correlation&subscription&status` | Filter form (app, topic or pattern, key, correlation id, subscription, status) and list |
| `/admin/messages/{id}` | Who published it, payload (not that of a `Message::private`, such as a sign-in code), headers, deliveries, timeline and causing message |
| `/admin/deliveries?app&subscription&status&topic` | Filter form, list, "retry all matching", pause / resume the subscription |
| `/admin/deliveries/{id}` | Attempts with outcome, timing, worker and error; retry now, skip |
| `/admin/timeline/{correlation}` | One story end to end, across apps |
| `/admin/schedules?app`, `/admin/schedules/{name}` | Next and last run; run now, pause, resume |
| `/admin/log` | Replays, skips and pauses: who, when, what (`bus.admin_log`) |

The admin site shows them at `/admin/bus/…` (ADR-0024). Actions: `admin.bus.messages.filter`,
`admin.bus.deliveries.filter`, `admin.bus.replay`, `admin.bus.replay_matching`, `admin.bus.skip`,
`admin.bus.subscription.{pause,resume}`, `admin.bus.schedule.{pause,resume,run}`. Each moves a delivery,
subscription or schedule only out of a given state (and says so when it no longer is), so repeating one is
harmless and the bus app keeps no idempotency records. The same operations are plain functions
(`bus::ops`, `bus::inspect`) for a CLI. An app's own screens may show a count from `bus::inspect` (the
store's dead deliveries) and point to the Bus section; they never act on the bus themselves.

`tracing` spans carry `message_id`, `delivery_id`, `correlation_id` and `subscription`.

## 5. Tables (schema `bus`)

| Table | Holds |
|---|---|
| `messages` | `id` (UUID v7), `topic`, `app` (generated: the topic's first segment), `key`, `payload` jsonb, `headers` jsonb, `dedup_key` (unique when set), `correlation_id`, `causation_id`, `published_at`, `available_at` |
| `subscriptions` | `name` (`<app>.…`), `app`, `pattern`, retry policy, `status` (`active`, `paused`, `retired`), `updated_at` |
| `deliveries` | `id` (bigint), `message_id`, `subscription`, `key`, `status`, `attempts`, `next_attempt_at`, `locked_until`, `locked_by`, `result` jsonb, `last_error`, `finished_at`; indexes for claiming and per-key ordering |
| `attempts` | `delivery_id`, `n`, `started_at`, `finished_at`, `outcome`, `error`, `worker` |
| `schedules` | `name` (`<app>.…`), `app`, `topic` (the app's own), `payload`, `every_secs` or `run_at`, `next_run_at`, `last_run_at`, `paused`, `source` (`code` / `runtime`) |
| `admin_log` | Replays, skips, pauses: `actor`, `action`, `target`, `note` |
| `schema_version` | The crate's own migrations |

The crate owns its migrations and applies them at start-up (`bus::migrate(&pool)`), in its own schema with
its own version table, so apps keep their `migrations/` as they are. Its queries are compile-time checked
against its own offline cache (`bus/.sqlx`): `bus/sqlx.toml` points its macros at `BUS_DATABASE_URL`, so an
app building it with its own `DATABASE_URL` still uses the cache. `just bus-prepare` builds schema `bus` in a
scratch database next to `baldosa_dev` (never the shared one) and refreshes the cache (CI checks it with `bus/prepare.sh --check`). Workers,
beat, lease, handler timeout, batch size and back-off defaults are in each app's `[<app>.bus]`;
payload, headers, name, key and error sizes in `[limits.bus]` ([Limits](../../tiles/docs/limits.md) §8);
the upkeep's (lease release, retention, pruning) in the bus app's `[bus.upkeep]`. The crate has no
defaults of its own.

## 6. What it is not

- Not a cross-database bus: it lives in the one database every app uses. An app answering another app
  publishes on its own topics (`tiles.grant.result` answers `store.grant.issued`).
- Not for high volume: thousands of messages a minute are fine; it is not Kafka.
- Not a workflow engine: a chain is handlers publishing the next message; the correlation id lets you see it
  as one story.

## 7. Users and topics

Every app runs its part of the bus (`Bus::builder(pool, "<app>", …)` in its `jobs`). Topics in this
table are published only by the app in their first segment; a subscription `<app>.<name>` runs in that
app. Payloads, keys and the reasons behind each are in the owning app's doc.

| Topic | Published by (what) | Subscriptions |
|---|---|---|
| `identity.user.created`, `.first_sign_in`, `.updated`, `.suspended`, `.restored`, `.erased` | identity, in the change's transaction, with the person's `profile` ([Identity §14](../../identity/docs/identity.md#14-people-before-they-sign-in-and-events)); key = user id | `messaging.people-sync`, `tiles.people`, `todos.people`, `cms.people`, `store.people` (each `identity.user.*`; ADR-0037); `stats.people` (`identity.user.*`); `cms.shares-forget-people`, `scribe.people-forget` (`.erased`) |
| `identity.people.erase` | identity's schedule `people-erase` (people who never signed in) | `identity.people-erase` |
| `tiles.rental.started`, `.renewed`, `.listing_changed`, `.ended`, `.restated` | Baldosa (`tiles::events`); key = the renter | `stats.rentals` (`tiles.rental.*`) |
| `tiles.listing.hidden`, `.unhidden`, `.reported`; `tiles.report.resolved` | Baldosa (`tiles::events`); key = the listing | none yet (history in the bus admin) |
| `tiles.wall.measure`, `tiles.wall.measured` | Baldosa's schedule `wall-measure`; how many tiles there are and how many are lit | `tiles.wall-measure`; `stats.wall` |
| `stats.tiles.wall_opened`, `.tile_opened`, `.link_followed`, `.picture_chosen` | stats, for the web app: what happened there, one message each ([Stats §2](../../stats/docs/stats.md#2-events)); no key | `stats.events` |
| `stats.rentals.wanted` | stats, once: which tiles are up already? | `tiles.rentals-restate` (answers with `tiles.rental.restated`) |
| `tiles.rentals.sweep`, `tiles.rentals.remind` | Baldosa's schedules (sweeper on) | `tiles.rentals-sweep`, `tiles.rentals-remind` (asks messaging for rental reminders, [Coins §6](../../tiles/docs/coins-and-rentals.md#6-rental-lifecycle)) |
| `tiles.wallet.capture`, `.release`, `.grant`, `.reconcile` | Baldosa's coin calls to the store's wallet | `tiles.wallet-*` |
| `tiles.publish.listing`, `.unpublish`, `.chunk`, `.purge-image`, `.world` | Baldosa, in the transaction of every change to public content (ADR-0041); `.world` supersedes ([Published content §5](../../tiles/docs/published-content.md#5-publisher)) | `tiles.publisher` |
| `tiles.tile-images.render` | Baldosa (CMS link on): a new picture, or one back after moderation | `tiles.tile-images-render` |
| `tiles.media.cleanup` | Baldosa's schedule `media-cleanup` (daily) | `tiles.media-cleanup` |
| `tiles.idempotency.sweep` | Baldosa's schedule | `tiles.idempotency-sweep` |
| `store.coins.asked`, `store.coins.answered` | store, when somebody asks for coins and when that is answered ([Store §7](../../store/docs/store.md#7-the-wallet)): `request_id`, and `app` or `given`; key = user id | nobody yet |
| `tiles.grant.result` | Baldosa's answer to a `tiles.*` grant | `store.lines` (`*.grant.result`) |
| `tiles.messaging.request` | Baldosa asks for a message (`messaging_client::request`) | `messaging.requests` (`*.messaging.request`) |
| `todos.task-body.sync`, `todos.task-body.delete` | Tasks: a description to the CMS; the body of a deleted task | `todos.task-body-sync`, `todos.task-body-delete` |
| `cms.document.saved`, `cms.document.deleted` | the CMS, in the document's transaction ([Templates and documents](../../cms/docs/content-templates.md) §8) | `tiles.ads-project`, `todos.task-body-project`, `messaging.copy-check` (each `cms.document.*`, filtering on template) |
| `cms.page.created`, `.updated`, `.published`, `.unpublished`, `.deleted` | the CMS (`cms::content::events`); key = page id | none yet |
| `cms.page.shared` | the CMS, when a restricted page is shared with someone ([Shared pages](../../cms/docs/shared-pages-and-print.md)) | none yet |
| `cms.media.image.submitted`, `cms.media.image.settled`, `cms.media.cleanup` | the CMS's picture processing and daily cleanup | `cms.media-process`, `cms.documents-image-settled`, `cms.media-cleanup` |
| `store.stripe.event`, `store.payment.result`, `store.payment.settle`, `store.order.paid`, `store.order.refunded` | the store's checkout ([Store §5](../../store/docs/store.md#5-events-the-pubsub-interface)) | `store.payments`, `store.settlement`, `store.orders`, `store.fulfil`, `store.receipt` |
| `store.grant.issued`, `store.grant.revoke_requested` | the store, per order line ([Store contract](../../store/docs/store-contract.md)) | `store.wallet` (coin grants), `tiles.grants` (`tiles.*` grant types) |
| `store.grant.result` | the store's answer for its own (`wallet`) grants | `store.lines` |
| `store.wallet.hold.expire`, `store.stripe.reconcile`, `store.subscribers.refresh`, `store.lines.dead_scan`, `store.idempotency.sweep` | the store's delayed messages and schedules | `store.holds`, `store.stripe-reconcile`, `store.subscribers-refresh`, `store.dead-scan`, `store.idempotency-sweep` |
| `store.messaging.request` | the store asks for receipts | `messaging.requests` |
| `messaging.message.requested`, `messaging.dispatch.send.<channel>[.bulk]`, `messaging.campaign.started`, `messaging.campaign.page`, `messaging.provider.event` | messaging's own flow ([Messaging §7](../../messaging/docs/messaging.md#7-the-flow-on-the-bus)) | `messaging.message-plan`, `messaging.dispatch-send.*`, `messaging.campaign-*`, `messaging.dispatch-status` |
| `messaging.device.notify` | messaging, in the transaction of the send: a notification for a person's mosaic devices ([Messaging §5a](../../messaging/docs/messaging.md#5a-the-device-channel)); key = user id | `mosaic.notifications` |
| `scribe.session.started`, `scribe.session.ended` | scribe, when listening begins and when it is over ([Scribe §4](../../scribe/docs/scribe.md#4-sessions)), never with what was said; key = user id | nobody yet |
| `scribe.sessions.look` | scribe's schedule: sessions that nobody stopped | `scribe.sessions-look` |
| `scribe.recording.finished`, `scribe.recordings.deleted` | scribe: a part of a recording to the bucket; the files of a deleted session | `scribe.recordings-store`, `scribe.recordings-delete` |
| `mosaic.app.uploaded` | mosaic, for every new version an admin can publish ([Apps §8](../../mosaic/docs/apps.md#8-versions-and-publishing)); key = app id | none yet |
| `mosaic.app.published`, `.withdrawn` | mosaic's store ([Apps](../../mosaic/docs/apps.md)); key = app id | `mosaic.packages`, `mosaic.packages-withdrawn` (write the bucket) |
| `mosaic.app.installed`, `.uninstalled`, `.updated`; `mosaic.device.registered`, `.started`, `.paired`, `.released`, `.renamed` | mosaic, in the transaction of the change; key = device id | none yet |
| `mosaic.notification.requested` | mosaic's command `notify`, now or at a time ([Notifications](../../mosaic/docs/notifications.md)); no key | `mosaic.notifications-fan-out` |
| `mosaic.notification.opened` | mosaic, when a notification is first opened on a device; key = device id | none yet |
| `mosaic.notifications.prune`, `mosaic.activity.prune` | mosaic's daily schedules | `mosaic.notifications-prune`, `mosaic.activity-prune` |
| `messaging.provider_events.prune`, `messaging.idempotency.sweep` | messaging's schedules | `messaging.provider-events-prune`, `messaging.idempotency-sweep` |

- **Answering another app** is publishing on one's own topic: a grant for Baldosa is answered on
  `tiles.grant.result`, and the store believes an answer only from the app that owns the grant type
  (`[subscribers.<id>] app`).
- **Asking messaging** is publishing `<app>.messaging.request`; messaging takes it only from apps listed
  in its `[apps]` (and from itself), keyed `<app>:<first recipient>` so one dead request blocks only that
  app's requests for that person.
- A service that is down or a link that is off only delays these: the messages wait and retry.
