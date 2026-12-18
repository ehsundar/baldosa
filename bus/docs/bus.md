# Bus (pub/sub, retries, schedules on PostgreSQL)

> **Status: built (2026-12-12).** Decision: [ADR-0027](../../docs/adr/0027-postgres-bus.md). Crate `bus/`; first user:
> Baldosa's sweepers (§7).

**Summary.** `bus` is a small shared Rust crate (`bus/`, like `bui-server`) that gives any app on the
platform a message bus inside **its own PostgreSQL database**: publish a message to a topic, fan it out to
every subscription, run each subscription's handler with retries and back-off, dead-letter what keeps
failing, and fire scheduled or delayed messages on a **one-second beat**. Every message, delivery and attempt
is kept for a while, so "what happened to order X" is a query or an admin screen, not a log search. It knows
nothing about stores, coins or tiles: topics and payloads are strings and JSON. No new dependencies: `sqlx`,
`tokio`, `serde`, `serde_json`, `uuid`, `time`, `thiserror`, `tracing` (and `bui` for the admin screens),
which every app already has; no broker process.

---

## 1. Ideas

| Term | Meaning |
|---|---|
| **Topic** | A dotted name: `order.paid`, `grant.issued`, `stripe.event`. Just a string |
| **Message** | `topic`, JSON `payload`, optional `key` (ordering), `dedup_key`, `correlation_id`, `causation_id`, `available_at` |
| **Subscription** | A named consumer of a topic pattern (`grant.*`), with its retry policy. Each gets its own copy (fan-out) |
| **Delivery** | One message for one subscription: `pending → running → done / failed → … → dead`, or `skipped` |
| **Attempt** | One run of a handler for a delivery: start, end, outcome, error or result. The history |
| **Schedule** | A named message published every N seconds, or once at a time; driven by the beat |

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
// `Publisher` holds the `[limits.bus]` caps: `bus.publisher()`, or `Publisher::new(limits)` before the
// bus is built. Keep one in the app's state.
publisher.publish(&mut *tx, Message::new("order.paid", json!({ "order_id": id }))
    .key(user_id.to_string())          // deliveries with the same key run in order, per subscription
    .dedup(format!("order.paid:{id}")) // a second publish with the same dedup key is a no-op
    .correlation(id)                   // ties a whole chain together (the order)
    .caused_by(&incoming)              // the message being handled, if any
    .delay(Duration::from_secs(30)))   // or .at(when): delayed / scheduled
    .await?;

// Subscribing: at start-up, in code (after `bus::migrate(&pool)`).
let bus = Bus::builder(pool, config.bus, config.limits.bus)
    .state(Arc::new(config.clone()))                             // handlers: ctx.state::<Arc<Config>>()
    .subscribe("fulfil", "order.paid", fulfil::handle)           // local, transactional
    .subscribe("wallet", "grant.issued", wallet::apply_coins)    // filters on payload itself
    .subscribe_with("deliver.baldosa", "grant.*", deliver::baldosa,
        Retry::exponential(Duration::from_secs(5), Duration::from_secs(3600)).max_attempts(30))
    .schedule("reconcile-stripe", "stripe.reconcile", Every::secs(300))
    .build().await?;
tokio::spawn(bus.run(shutdown));                                 // a watch::Receiver<bool>
```

A handler gets the delivery and an **open transaction**:

```rust
async fn handle(ctx: &mut Ctx, msg: &Delivered) -> Result<Outcome, HandlerError>;
// ctx.tx()       the transaction (committed with the delivery's `done`)
// ctx.publish(m) publishes in it, caused by and correlated with `msg`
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
- **Remote handlers** (HTTP to another app) are at least once: the call happens before the commit. They must
  send an idempotency key (the delivery id or a business id) and the receiver must honour it.
- Handlers are plain async functions; no trait objects to implement, no macros. Each runs in its own task:
  a panic or a run past `handler_timeout_secs` is a retry (attempt outcome `panic` / `timeout`).
- `Bus::drain()` (handle what is due now, once each) and `Bus::beat_once()` run the same code by hand, for
  tests and tools.

## 3. Behaviour

- **Fan-out at publish.** `publish` inserts the message and one delivery per subscription whose pattern
  matches (`*` matches one segment, `#` the rest). Subscriptions are rows (`bus.subscriptions`) upserted
  from code at start-up, so a message published while a consumer is being deployed still gets its delivery.
  A subscription removed from code is marked `retired`; its pending deliveries stay visible until purged.
- **Claiming.** Workers (`bus.workers`, default 4) take due deliveries with
  `FOR UPDATE SKIP LOCKED`, set `running` and a lease (`locked_until`). A worker that dies leaves an expired
  lease; the beat puts such deliveries back to `failed` with "lease expired" as the attempt's error.
- **Ordering by key** (optional): a delivery is not claimed while an earlier delivery with the same
  `(subscription, key)` is not finished (`done`, `skipped` or `dead`). A dead one blocks its key until it is
  replayed or skipped by the admin, which is the point: nothing for that user happens out of order.
- **Back-off**: `min(max, base × 2^(attempt−1))` ± 20 % jitter; per subscription; defaults in config.
- **Wake-ups**: an `AFTER INSERT` trigger does `pg_notify('bus', topic)`; workers `LISTEN` through `sqlx`'s
  `PgListener`. The beat covers missed notifications, delays and retries.
- **The beat** (one task per process; each beat is one transaction holding
  `pg_try_advisory_xact_lock(hashtext('bus.beat'))`, so one process leads when several run): every second
  it (1) publishes due schedules and moves `next_run_at`, (2) releases expired leases, (3) wakes this
  process's workers if any of its deliveries is due. It prunes old rows every `prune_every_secs`.
- **Lost work stays exactly once.** A worker marks a delivery done only if it is still `running` with the
  attempt it claimed; if the beat took it back meanwhile (lease expired), the handler's transaction is
  rolled back instead.
- **Schedules**: `Every::secs(n)` or `Once::at(t)`, defined in code or created at run time (e.g. "expire this
  hold at 12:03" — though that is simpler as a delayed message). A schedule run is a normal message with
  `dedup_key = schedule:<name>:<due time>`, so two leaders can never fire the same tick twice. No cron syntax
  (no parser dependency); a schedule that must run "daily at 03:00" uses `Once::at` and reschedules itself.
- **Retention**: `done` and `skipped` deliveries and their messages are kept `bus.retention_days` (default
  30), `dead` ones until handled, then the same. Attempts go with their delivery. Business records (orders,
  ledger) never depend on the bus's history; it is for seeing and debugging.

## 4. Seeing what happens

Everything is in schema `bus` of the app's own database, so `psql` works:

```sql
SELECT * FROM bus.timeline WHERE correlation_id = '0193…';   -- a view: messages, deliveries, attempts in order
```

The crate also offers ready-made **admin screens** (BUI, feature `admin`) that an app mounts in its admin
section, needing `<app>.admin.view` to look and `<app>.admin.bus.*` to act:

| Screen | Shows / does |
|---|---|
| Overview | Per subscription: pending, running, failed, dead, oldest due, last success; schedules with next run |
| Messages | Search by topic, key, correlation id, time; a message's payload and its deliveries |
| Timeline | A correlation id end to end: who published what, which handler ran, each attempt's outcome and timing |
| Dead letters | Replay (a new attempt, same delivery id), skip with a note; both audited |
| Schedules | Pause, resume, run now |

As built (`bus::admin`), under `/admin/bus`; the app adds one screen route and one action route per entry
and a section entry (Baldosa: `ui::screens::admin::bus`):

| Route | Screen |
|---|---|
| `/admin/bus` | Subscriptions with waiting / retrying / dead counts, "retry all dead", recent topics |
| `/admin/bus/messages?topic&key&correlation&subscription&status` | Filter form (topic may be a pattern) and list |
| `/admin/bus/messages/{id}` | Payload, headers, deliveries, timeline and causing message |
| `/admin/bus/deliveries?subscription&status&topic` | Filter form, list, "retry all matching", pause / resume the subscription |
| `/admin/bus/deliveries/{id}` | Attempts with outcome, timing, worker and error; retry now, skip |
| `/admin/bus/timeline/{correlation}` | One story end to end |
| `/admin/bus/schedules`, `/admin/bus/schedules/{name}` | Next and last run; run now, pause, resume |
| `/admin/bus/log` | Replays, skips and pauses: who, when, what (`bus.admin_log`) |

Actions: `admin.bus.messages.filter`, `admin.bus.deliveries.filter`, `admin.bus.replay`,
`admin.bus.replay_matching`, `admin.bus.skip`, `admin.bus.subscription.{pause,resume}`,
`admin.bus.schedule.{pause,resume,run}`. The same operations are plain functions (`bus::ops`, `bus::inspect`)
for a CLI.

`tracing` spans carry `message_id`, `delivery_id`, `correlation_id` and `subscription`.

## 5. Tables (schema `bus`)

| Table | Holds |
|---|---|
| `messages` | `id` (UUID v7), `topic`, `key`, `payload` jsonb, `headers` jsonb, `dedup_key` (unique when set), `correlation_id`, `causation_id`, `published_at`, `available_at` |
| `subscriptions` | `name`, `pattern`, retry policy, `status` (`active`, `paused`, `retired`), `updated_at` |
| `deliveries` | `id` (bigint), `message_id`, `subscription`, `key`, `status`, `attempts`, `next_attempt_at`, `locked_until`, `locked_by`, `result` jsonb, `last_error`, `finished_at`; indexes for claiming and per-key ordering |
| `attempts` | `delivery_id`, `n`, `started_at`, `finished_at`, `outcome`, `error`, `worker` |
| `schedules` | `name`, `topic`, `payload`, `every_secs` or `run_at`, `next_run_at`, `last_run_at`, `paused`, `source` (`code` / `runtime`) |
| `admin_log` | Replays, skips, pauses: `actor`, `action`, `target`, `note` |
| `schema_version` | The crate's own migrations |

The crate owns its migrations and applies them at start-up (`bus::migrate(&pool)`), in its own schema with
its own version table, so apps keep their `migrations/` as they are. Its queries are compile-time checked
against its own offline cache (`bus/.sqlx`): `bus/sqlx.toml` points its macros at `BUS_DATABASE_URL`, so an
app building it with its own `DATABASE_URL` still uses the cache. `just bus-prepare` rebuilds schema `bus`
in the dev `bus` database and refreshes the cache (CI checks it with `bus/prepare.sh --check`). Workers,
beat, lease, handler timeout, retention, batch size and back-off defaults are in each app's `[bus]`;
payload, headers, name, key and error sizes in `[limits.bus]` ([Limits](../../tiles/docs/limits.md) §8). The crate has
no defaults of its own.

## 6. What it is not

- Not a cross-database bus: each app has its own. Talking to another app is a handler that calls that app
  (and, in the other app, perhaps a publish of its own).
- Not for high volume: thousands of messages a minute are fine; it is not Kafka.
- Not a workflow engine: a chain is handlers publishing the next message; the correlation id lets you see it
  as one story.

## 7. Users

- **Baldosa's sweepers** (`tiles::jobs`): schedule `rentals-sweep` (every `sweeper.interval_secs`,
  topic `rentals.sweep`) runs `rentals::sweep`; `idempotency-sweep` (every
  `limits.api.idempotency_sweep_secs`, topic `idempotency.sweep`) deletes expired action results. The
  loops they replaced are gone; `baldosa tiles admin sweep` still runs one rental pass by hand. With the
  messaging link on, `rentals-remind` (every `sweeper.interval_secs`, topic `rentals.remind`) asks for
  rental reminders and `deliver.messaging` posts them ([Coins §6](../../tiles/docs/coins-and-rentals.md#6-rental-lifecycle)).
- **The store** ([Store §5](../../store/docs/store.md#5-events-the-pubsub-interface)), when it is built: every payment
  result and every fulfilment, coins included, goes through the bus.
- Later, if it earns its place: Baldosa's publisher outbox, the image worker's queue, Finexito reminders.
  None of them must move.
- **Content** ([ADR-0029](../../docs/adr/0029-cms-templates-and-documents.md), [Templates and documents](../../cms/docs/content-templates.md) §0, §8):
  - the CMS: picture processing (`media.image.submitted` → `media-process`, then `media.image.settled`),
    the daily media cleanup, and one delivery subscription per connected app (`deliver.<app>` on
    `document.*`) that signs and POSTs each event to the app;
  - the apps re-publish what they receive on their own bus as `cms.document.saved` / `cms.document.deleted`;
  - Baldosa: `ads-project` (the ad projection), `tile-images-render` (`tile-images.render`) and the scheduled
    `tile-images-sweep`;
  - Finexito: `task-body-sync` (`task-body.sync`, a description to the CMS), `task-body-project` and the
    scheduled `task-bodies-sweep`.

  A service that is down or a link that is off only delays these: the messages wait and retry. Baldosa's
  publisher outbox has **not** moved yet (it already recovers on its own; see §0 of Templates and documents).
- **Identity** ([Identity §14](../../identity/docs/identity.md#14-people-before-they-sign-in-and-events)): `user.created`,
  `user.first_sign_in`, `user.suspended`, `user.restored`, `user.erased`; one `deliver.<subscriber>` per
  connected `[subscribers.*]`; the schedule `people-erase` (people who never signed in, after
  `people.never_signed_in_erase_days`). Its screens are on the admin site under Platform → Bus.
- **Messaging** ([Messaging §7](../../messaging/docs/messaging.md#7-the-flow-on-the-bus)): apps request messages through a
  remote subscription `deliver.messaging` (Baldosa and the store, step 5); inside messaging, `message-plan`, `dispatch-send.<channel>`,
  `dispatch-status`, `copy-check` and campaign fan-out are bus subscriptions.
- **Domain events with no subscriber yet** (history in `/admin/bus`, kept `retention_days`; a later consumer
  subscribes to the pattern it needs), each published in the transaction of the change:
  - the CMS: `page.created`, `page.updated` (details, blocks, a restored revision), `page.published`,
    `page.unpublished`, `page.deleted` (`cms::content::events`; key = page id; payload `page_id`, `space`,
    `path`, `kind`, `title`, `by`, `revision` when published);
  - Baldosa (`tiles::events`; key = the renter or the listing): `rental.started`, `rental.renewed`
    (`rental_id`, `renter_id`, `x`, `y`, `until`, `paid_with`), `rental.listing_changed` (an ad attached),
    `rental.ended` (`status` `grace` or `expired`), `listing.hidden` / `listing.unhidden` (an admin),
    `listing.reported`, `report.resolved`.
