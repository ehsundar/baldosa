# Store and wallet

> **Status: phases 1 and 2 built (2026-12-12)**, see §15: catalogue, the dev and Stripe payment providers,
> coin purchases, orders, invoices and credit notes, refunds and coin reversals, the bus flow with the
> reconciler, the wallet with vouchers and holds, the admin section, seeds and the ledger import endpoints.
> Baldosa's ledger move is built and Baldosa's own ledger retired ([ADR-0028](../../docs/adr/0028-baldosa-local-ledger-retired.md)).
> Not built: subscriptions, Stripe Tax. Decisions:
> [ADR-0025](../../docs/adr/0025-store-service-and-grant-events.md) (the store, its events and Stripe),
> [ADR-0026](../../docs/adr/0026-platform-wallet.md) (one platform coin wallet, next to the store),
> [ADR-0027](../../docs/adr/0027-postgres-bus.md) (the Postgres bus that carries payments and fulfilment).

**Summary.** The store is a platform service at `https://baldosa.app/store/` that sells **digital
products** for every app, for money in any currency (Stripe) or for coins. It owns everything about a sale: the catalogue,
orders, payments, invoices, refunds, history and, later, subscriptions. It does **not** know what a product
*means*. A product is a price plus a list of **grants**, small JSON payloads addressed to an app
(`tiles.tile_pass × 3`). When an order is paid the store **publishes grant events**; the app that owns
the grant type subscribes, turns the JSON into something real (passes, a plan, a feature) and answers with
an acknowledgement. Payments and fulfilment run on the shared Postgres [bus](../../bus/docs/bus.md): deliveries are retried with
back-off, land in a dead-letter list the admin can see and replay, and every step is kept as history. Next to the shop, in the same service and database, lives the **wallet**: the
platform's one coin ledger (moved out of Baldosa), which other apps spend through holds. The store stays
when apps come and go: adding a product for a new app needs no store release.

---

## 1. Who does what

| The store (shop + wallet) | The app that owns a grant type |
|---|---|
| Catalogue: plans, products, prices, revisions | Declares its grant types: name, JSON Schema of the payload, whether it can be revoked |
| Checkout (Stripe, dev provider, coins) | Describes a grant for display (a static summary, stored with the product revision) |
| Orders, payments, receipts, invoices and credit notes | Turns a grant into its own state (`3 tile passes, 30 days each`) |
| The event log, delivery, retries, dead letters | Acknowledges: `applied`, `rejected` (permanent, with reason) or `retry` |
| Refunds, and asking apps to revoke | Revokes what it still can, says what was already used |
| The coin wallet, vouchers, coin grants | Spends coins through a hold → capture / release |
| History screens, admin, audit | Its own screens for what was granted (Baldosa: "Your passes") |
| Later: subscriptions, renewals, dunning | Later: reacts to `subscription.*` events like any others |

Coins are the one grant type the store handles itself (`wallet.coins`), inside the transaction that marks the
order paid.

**Digital goods** shape the rest: no shipping, addresses or stock; delivery is instant, so checkout asks for
consent to immediate supply (and the loss of the right of withdrawal, EU/UK) before payment; a sale can be
undone only as far as the grant is unused; the iOS app shows no buy buttons (App Store rules require
In-App Purchase for digital goods, [ADR-0010](../../docs/adr/0010-future-monetisation-options.md)), so store screens
offer `buy` only to web clients (BUI capability filtering).

## 2. Pieces

```mermaid
flowchart LR
    b[Browser] --> gw[Caddy]
    gw -- /store/* --> web[/srv/www/store: static build/]
    gw -- /store/api/* → forward_auth --> st[store :8085]
    stripe[[Stripe]] -- webhook /store/api/webhooks/stripe --> gw
    st -- Checkout Sessions, refunds --> stripe
    st -- socket, peer --> pg[(PostgreSQL baldosa<br/>schema store, schema bus)]
    st -- store.grant.* on the bus --> ba[tiles]
    ba -- tiles.grant.result on the bus --> st
    st -- grant types, describe: signed HTTP --> ba
    ba -- holds / capture / release --> st
```

| Piece | Where | What |
|---|---|---|
| Server | `store/server` (crate `store`) → the `baldosa` binary, `baldosa.service`, `127.0.0.1:8085` (public API) and `127.0.0.1:8086` (internal, never routed) | Modules `shop`, `wallet`, `subscribers`; BUI screens and actions; the Stripe webhook; the [bus](../../bus/docs/bus.md) runtime (handlers, deliveries to apps, schedules) |
| Web app | `store/web` → `/srv/www/store` | `createApp({ appId: 'store', nav: Shop, Orders, Wallet })` |
| Sign-in | identity, app id `store`, path `/store` | Browsing is public; buying, history and the wallet need sign-in |
| Data | host PostgreSQL, database `store` | `store/server/migrations/` |
| Admin | two sections on the admin site: **Store** and **Wallet** | §10 |

## 3. Catalogue

```mermaid
flowchart LR
    plan[Plan<br/>tiles-passes] --> p1[Product<br/>tiles-3-renew-2]
    p1 --> rev[Revision 3<br/>immutable JSON + app displays]
    rev --> price1[Price 10.00 USD]
    rev --> price2[Price 45 coins]
    rev --> g1[Grant tiles.tile_pass × 3]
    rev --> g2[Grant tiles.renewal_pass × 2]
```

- A **plan** groups products for one page (`/store/plans/tiles-passes`): slug, name, description (or a CMS
  fragment), order, visibility. Apps link straight to a plan, optionally with `?return=` (their own path).
- A **product** has a stable `sku` and a series of immutable **revisions**. Saving the JSON creates a new
  revision; orders point at the revision they were bought from, so history, invoices and refunds never change
  when a product is edited. Archiving a product hides it; nothing is ever deleted.
- **Prices** are a map from currency to amount: any ISO 4217 currency Stripe supports, plus `coin`. A
  product may list as many as it likes (10.00 USD, 9.50 EUR, 8.00 GBP, 1 500 JPY *or* 45 coins); there is
  no base currency and no conversion at sale time. Amounts are integers in the currency's **minor units**
  with the currency's own exponent (`usd` 2 → cents, `jpy` 0, `kwd` 3), taken from one table in
  `store::currency` (`currency::exponent`), which also formats them. Unknown currencies are refused when the
  product is saved.
- **Which price a buyer sees**: their choice on the product page, defaulting to the first of their
  remembered currency, the currency of their country (`CF-IPCountry` → `[payments] country_currency`), then
  `[payments] default_currency`. Only currencies the product lists and `[payments] currencies` allows are
  offered.
- `"coin": "auto"` derives the coin price from one money price using `[coins] per_major_unit`
  (`{ usd = 5, eur = 5.5, … }`; the product names which price is the source with `"coin": "auto:usd"`, or the
  first listed currency that has a factor), so the factor lives in one place. A coin product's coin amount is
  always explicit in its grant.
- **Grants**: `type`, `quantity`, `params`. The store checks `params` against the JSON Schema the app
  declared for that type, then asks the app to **describe** the grant and keeps the answer with the revision
  (§5.2). The store never interprets `params`.
- **Availability**: a product is buyable only while every grant type it uses is declared by a subscribed,
  healthy app. An app that is removed takes its products off sale on its own; its past orders stay readable.
- Optional per-product caps: `max_per_user` (lifetime), `active_window` (`starts_at`, `ends_at`).

### 3.1 Product JSON (what the admin pastes)

```json
{
  "sku": "tiles-3-renew-2",
  "plan": "tiles-passes",
  "name": "Starter pack",
  "description": "Three tiles for a month, and two extra months.",
  "prices": { "usd": 1000, "eur": 950, "gbp": 800, "jpy": 1500, "coin": "auto:usd" },
  "grants": [
    { "type": "tiles.tile_pass", "quantity": 3, "params": { "days": 30 } },
    { "type": "tiles.renewal_pass", "quantity": 2, "params": { "days": 30 } }
  ],
  "max_per_user": null
}
```

```json
{
  "sku": "coins-100",
  "plan": "coins",
  "name": "100 coins",
  "prices": { "usd": 2000, "eur": 1900 },
  "grants": [ { "type": "wallet.coins", "quantity": 100 } ]
}
```

The admin editor validates on save and shows field errors from the schema (`grants[0].params.days: must be
at least 1`).

### 3.2 The catalogue as code

Plans and products live in the repository, in [`store/catalogue.json`](../catalogue.json):
`{ "plans": [ { slug, name, description?, cms_fragment?, position?, visible? } ], "products": [ <product JSON
as in §3.1> ] }`. The file is compiled into the store binary, so it ships with every store release.

- A plan with `"visible": false` is off the shop, and so are its products: their pages are not found and buying them is
  refused, also through a direct link. Both plans are hidden since 2026-12-28, until after the demo.
- `store catalogue apply [--dry-run] [--file PATH]` makes the database match it: plans are created or updated
  when something differs, and plans missing from the file are hidden; products get a new revision when their
  JSON changed (validated and described by their apps exactly like the admin editor), archived products in
  the file go back on sale, and products missing from the file are **archived** (off sale; orders keep their
  history). A second run changes nothing. `--dry-run` reports what would change without writing or calling
  apps. Anything that cannot be applied (invalid JSON, an app not answering) is reported and the command
  exits 1; the rest is still applied.
- **The deploy runs it** after every store release (`platform run store catalogue apply`), and a failure
  fails the deploy. Changing what is on sale is a pull request to `store/catalogue.json`.
- With `[catalogue] from_repo = true` (the default) the admin site shows plans and products **read-only**: no
  new plan or product, no JSON editor, no archive; `admin.plan.save`, `admin.product.save` and
  `admin.product.archive` answer `catalogue_from_repo`. Revisions written by the deploy show
  "repository" as their author.
- Nothing is created in Stripe: Checkout Sessions carry the price inline (`price_data`), so Stripe needs only
  the API key and the webhook.

## 4. Buying

### 4.1 With money (Stripe Checkout)

```mermaid
sequenceDiagram
    participant U as Browser
    participant S as store
    participant P as Stripe
    U->>S: action shop.checkout {sku, currency: eur, consent}
    S->>S: order (pending), snapshot of the revision
    S->>P: create Checkout Session (mode=payment, client_reference_id=order, invoice_creation)
    S-->>U: open_url to the session's page at Stripe (trusted)
    U->>P: pays
    P-->>U: back to /store/orders/{id} ("Confirming payment…", refreshes)
    P->>S: webhook checkout.session.completed (signed)
    S->>S: publish store.stripe.event (dedup by event id) → payments → store.payment.result → orders: paid, invoice → store.order.paid → fulfil → store.grant.issued × lines
    S-->>U: order page: paid; each grant pending → applied
```

- Payment providers sit behind a `PaymentProvider` trait: `stripe` (test keys locally, live in production)
  and `dev` (a local page with *Pay* and *Fail* buttons, refused in production, like dev sign-in), so the whole
  flow runs and is tested without Stripe.
- The webhook is the source of truth; the return page only shows the state. The webhook only checks the
  signature and publishes `store.stripe.event` (the bus's `dedup_key` is the Stripe event id, so a redelivery is a
  no-op) and answers 200; handling happens on the bus (§5.3). A **reconciler** (a bus schedule) asks Stripe
  about orders still pending after a few minutes (missed webhooks) and expires abandoned ones when their
  Checkout Session expires.
- **Currencies.** The Checkout Session is created in the currency the buyer chose, with the amount from the
  revision (`price_data`, no Stripe Price objects), so what they see in the store is what they pay. Stripe's
  Adaptive Pricing (Stripe converting one price into the buyer's currency) stays off: the order, the invoice
  and Stripe must agree on one amount.
- Every payment records two amounts: **charged** (currency and amount the buyer paid, which is the order's
  price) and **settled** (currency, amount and fee that reached the Stripe account, from the charge's balance
  transaction, filled in by the `settlement` step after the order is paid, so fulfilment never waits for it). A payment whose charged currency or amount differs from
  the order's is not accepted as payment for it: the order goes to `attention` and nothing is granted.
- `checkout.session.async_payment_succeeded / failed` are handled the same way for delayed methods.
- **As built.** The client is a few form-encoded REST calls with `reqwest` (`shop::stripe`, no SDK; base
  URL `[stripe] api_base`, a fake in tests). The session: `mode=payment`, one line with `price_data` in the
  chosen currency, `client_reference_id` and `metadata[order_id]` = the order, `customer_email`,
  `invoice_creation[enabled]` per `[stripe] invoice_creation`, success and cancel URLs
  `{public_url}/orders/{id}`, `expires_at` = now + `limits.stripe.session_expires_secs`, Stripe
  `Idempotency-Key` `checkout:<order>`. The order keeps the session's id (`provider_ref`), URL and expiry;
  the checkout answer and the buyer's own order page lead straight to the open session.
- The webhook (`POST /webhooks/stripe`, outside sign-in, the gateway's exact path) refuses a bad or
  stale `Stripe-Signature` (`limits.stripe.webhook_tolerance_secs`) with `400`, acknowledges events it does
  not handle, and publishes the six it does: `checkout.session.completed`, `…async_payment_succeeded`,
  `…async_payment_failed`, `…expired`, `charge.refunded`, `charge.dispute.created`. The `payments` handler
  (retries from `[limits.stripe]`) reads the settled amount and fee from the PaymentIntent's latest
  charge's balance transaction and Stripe's hosted invoice URL (kept on our invoice). A dispute puts the
  order in `attention`. Every `payment.result` of a Stripe order has the dedup key
  `payment.result:stripe:<order>`, so the webhook and the reconciler never both settle one.
- The reconciler is the `stripe-reconcile` schedule (every `limits.stripe.reconcile_secs`): pending Stripe
  orders older than `reconcile_after_secs` (up to `reconcile_batch` per run) are looked up; a paid session
  settles the order, an expired one expires it, an open one past its expiry is expired at Stripe first, and
  an order whose session was never created expires once it would have.
- A paid result and an "over" result (failed or expired) have separate dedup keys
  (`payment.result:stripe:<order>:paid` / `:over`), so money that arrives after an order expired is still
  recorded. The session's `expires_at` is fixed by the order's creation time, so a retried create sends the
  same parameters under the same Stripe `Idempotency-Key`; a checkout too old for a new session is refused.
- Stripe's special currencies are checked when a product is saved (`currency::stripe_step`): ISK, UGX, HUF and
  TWD amounts in multiples of 100 minor units (ISK and UGX are zero-decimal, sent as two-decimal amounts
  ending in 00), three-decimal currencies in multiples of 10.
- Internal requests both ways are signed over `<t>.<METHOD>.<path?query>.<raw body>`
  ([contract](store-contract.md#signing-both-directions)); the store checks them in one middleware.

### 4.2 With coins

`shop.buy_with_coins {sku}` is **one transaction** in the store's database: order, wallet transfer
`spend` (member → revenue, idempotent per order), order paid, and `store.order.paid` published in the same
transaction; fulfilment then follows the same bus path as a money order. No invoice (no money
changed hands); the order page is the receipt.

### 4.3 Order states

```mermaid
stateDiagram-v2
    [*] --> pending: checkout
    pending --> paid: payment confirmed
    pending --> expired: session expired / abandoned
    pending --> failed: payment failed
    paid --> fulfilled: every grant applied
    paid --> attention: a grant rejected or dead-lettered
    attention --> fulfilled: replayed and applied
    fulfilled --> refunded: admin refund (full)
    attention --> refunded
    fulfilled --> partly_refunded
```

Each grant line carries its own state: `pending → applied | rejected | dead`, then `revoking → revoked |
not_revocable`. The order's state is derived from its payment and its lines.

## 5. Events (the pub/sub interface)

The store gives grants to apps only through events on the one bus (ADR-0034); it asks them only what
their grant types are and how to describe one. Nothing about Baldosa or Tasks is compiled into the store.

### 5.1 Subscriptions

Each app is registered in the store's config, not in code:

```toml
[subscribers.tiles]
internal_url = "http://127.0.0.1:8090/internal/store"   # the app's internal listener
secret = ""          # HMAC key for the store's calls and the app's calls back (store.subscribers.tiles.secret)
app = "tiles"        # the app on the bus that answers for its grant types (empty: the subscriber id)
```

On start-up and every few minutes the store calls `GET {internal_url}/grant-types` and caches the answer:

```json
[{ "type": "tiles.tile_pass", "name": "Tile pass", "unit": "pass",
   "revocable": true, "params_schema": { "type": "object", "required": ["days"],
     "properties": { "days": { "type": "integer", "minimum": 1, "maximum": 60 } } } }]
```

A type must start with the subscriber's id (`tiles.`), so apps cannot claim each other's grants.
`wallet.*` belongs to the store.

### 5.2 Describing a grant (display)

When a product revision is saved, the store calls `POST {internal_url}/grants/describe` with each grant and
stores what comes back with the revision:

```json
{ "title": "3 tile passes", "lines": ["Rent any free tile for 30 days"], "icon": "grid" }
```

Product pages, orders and invoices render this snapshot; they never call the app at read time, so a page still
reads correctly after the app is gone.

### 5.3 Everything goes through the bus

The store's work runs on the one [bus](../../bus/docs/bus.md): every payment result and every
fulfilment, coins included, is a message with deliveries and attempts, tied together by the order id as
`correlation_id`. "What happened to order X" is one timeline in the admin site.

```mermaid
flowchart LR
    wh[Stripe webhook<br/>store raw event] -->|store.stripe.event| pay[payments<br/>local]
    dev[dev provider] -->|store.payment.result| ord
    pay -->|store.payment.result| ord[orders<br/>local: order paid, invoice]
    coins[shop.buy_with_coins<br/>local: coin spend] -->|store.order.paid| fan
    ord -->|store.order.paid| fan[fulfil<br/>local: one grant.issued per line]
    fan -->|store.grant.issued| wal[wallet<br/>local: wallet.coins → transfer]
    fan -->|store.grant.issued| app[tiles.grants<br/>in Baldosa: passes]
    wal -->|store.grant.result| res[lines<br/>local: line state, order state]
    app -->|tiles.grant.result| res
    sch[schedule every 300 s] -->|store.stripe.reconcile| rec[reconcile<br/>remote: ask Stripe]
    rec -->|store.payment.result| ord
```

Every topic is the store's own (`store.…`), except the answers apps publish on theirs
(`<app>.grant.result`).

| Topic | Published by | Payload (besides the bus's ids) |
|---|---|---|
| `store.stripe.event` | the webhook, after checking the signature, with `dedup_key` = Stripe event id | the raw event |
| `store.payment.result` | `payments`, `reconcile`, the dev provider | `order_id`, `outcome` (`paid`, `failed`, `expired`), charged and settled amounts |
| `store.order.paid` | `orders` (money) or `shop.buy_with_coins` (coins) | `order_id`, `user_id` |
| `store.grant.issued` | `fulfil`, one per order line, `key` = user id | `grant_id`, `order_id`, `user_id`, `grant_type`, `quantity`, `params` |
| `store.grant.revoke_requested` | a refund, one per line | `grant_id`, `reason` |
| `store.grant.result` / `<app>.grant.result` | `wallet` (the store's coin grants) / the app owning the grant type | `grant_id`, `status`, `summary` / `reason` / `used` |
| `store.order.refunded` | refunds | order summary |
| `store.payment.settle` | `orders`, after a Stripe charge is recorded | `payment_id`, `payment_intent`, `invoice`: the settled amount, fee and hosted invoice are fetched by `settlement` |
| `store.wallet.hold.expire` | one per hold, delayed by `limits.wallet.hold_ttl_secs` | `hold_id` |
| `store.stripe.reconcile`, `store.lines.dead_scan`, `store.subscribers.refresh`, `store.idempotency.sweep` | schedules | — |
| `store.messaging.request` | `receipt` | a message request ([Messaging §7](../../messaging/docs/messaging.md#7-the-flow-on-the-bus)) |
| later `store.subscription.*` | subscriptions | `subscription_id`, period |

- **Local handlers** (`payments`, `orders`, `fulfil`, `wallet`, `lines`) run in the transaction that marks
  their delivery done, so a coin credit, the order turning paid or an invoice number is written exactly once,
  and still appears as a message, a delivery and an attempt.
- **Apps answer on the bus.** The app owning a grant type subscribes to `store.grant.*` (Baldosa:
  `tiles.grants`), skips other apps' types and answers on its own `<app>.grant.result` in the
  transaction that applied the grant ([contract](store-contract.md#grants-on-the-bus)). The store's `lines`
  subscription (`*.grant.result`) believes an answer only from the app named by the owning subscriber's
  `app` (the store itself for `wallet`), ordered by user (`key`), back-off up to the subscription's
  attempts:

  | Answer | Meaning | Line |
  |---|---|---|
  | `"status":"applied","summary":"…"` | Done (or already done: the app keys by `grant_id`) | `applied` |
  | `"status":"rejected","reason":"…"` | Will never work (user suspended in the app, params no longer valid) | `rejected`, order `attention` |
  | `"status":"not_revocable","used":2` | For `revoke_requested`: some or all was used | recorded on the refund |
  | no answer yet: the app's delivery is retrying | Try again | `pending` |

- An app's delivery that runs out of attempts is **dead**: the `dead-scan` schedule marks its line `dead`,
  the order `attention`. The admin
  sees it on the Store overview and in the bus's dead letters, can **replay** it (same `grant_id`, so applying
  twice is impossible) or **refund** the order.
- Apps read `store.grant.*` on the one bus with their own subscription; there is no pull feed (removed
  with ADR-0034: nothing used it once grants went on the bus). The store keeps every grant event in
  `grant_events`, for its order screens and dead letters.
- Retries mean apps **must** be idempotent per `grant_id`; the contract tests' fake store publishes every
  event twice.

## 6. Invoices, receipts, refunds

- A paid **money** order gets an **invoice** with a gapless number per year (`EHS-2026-000042`, a locked
  counter row), the seller's details from `[seller]`, the buyer's name and email, the line(s) from the
  revision's display snapshot, amount and tax lines in the **currency charged** (formatted with its own
  exponent; the settled amount is not on the invoice) (none until Stripe Tax is switched on). It is
  immutable and rendered as a printable BUI screen (`/store/invoices/{id}`). Stripe's hosted invoice (from
  `invoice_creation`) is linked as well.
- **Receipt** (messaging step 5, [Messaging §15d](../../messaging/docs/messaging.md#15d-step-5-as-built-2026-12-17)): when an
  order is paid, with money or coins, the `receipt` subscription on `store.order.paid` asks messaging for
  `store.receipt` to the buyer (product, amount in the currency charged, time, short order number and a link
  to the order page, which is the receipt and links the invoice), published in its delivery's transaction
  on the bus as `store.messaging.request`. Messaging takes it while `[apps.store]` is in its config.
- A refund issues a **credit note** with its own number referencing the invoice.
- **Refunds** (admin, full or by amount) are always in the currency charged, never more than was charged
  less earlier refunds: Stripe refund → credit note → `store.grant.revoke_requested` per grant
  → coins taken back from the wallet when the balance allows (a shortfall is recorded, never forced
  negative) → the order shows what was revoked and what could not be. Refunds that Stripe reports itself
  (`charge.refunded`, disputes) go through the same path.
- Coin orders can be reversed by the admin (coins back, grants revoked); no credit note.
- **As built** (`shop::refunds`, admin action `admin.order.refund {order_id, amount?, reason, revoke}` on the
  admin order screen): an empty amount refunds everything left; amounts are typed in the currency charged
  (`4.50`). The provider refunds first (Stripe `POST /v1/refunds` against the charge's PaymentIntent with a
  stable `Idempotency-Key`; the dev provider pretends), then one transaction records the `refund` payment,
  the credit note (`EHS-CN-<year>-<seq>`, its own gapless series, `invoice_id` = the invoice, linked to the
  payment), the order's state (`partly_refunded` or `refunded`), the revokes and `order.refunded`. Grants are
  revoked when the order becomes fully refunded, or on a partial refund when the admin ticks *revoke*.
  `charge.refunded` records each Stripe refund once by its id (`re_…`, from the charge's refund list or
  `GET /v1/refunds`), never by totals, so a refund the admin made and its webhook are one refund. A refund
  names the charge it refunds (`refund_of`) and is in that charge's currency; an order paid twice (a late
  or mismatched payment) has a charge to choose; a charge in another currency than the invoice gets no
  credit note (it was never invoiced). The admin action needs an `Idempotency-Key` (the provider call's key
  derives from it).
- **Revokes** cover every line that was or may yet be applied (`applied`, `pending`, `dead`). A dead issue
  blocks later events for that user in the app's subscription (the bus orders per key), so a refund skips its order's dead
  `grant.issued` deliveries; a stuck issue is never replayed on a refunded order. An issue applied after its
  revoke was answered gets a new revoke at once.
- **Payment attention** (`orders.payment_attention`): a charge that does not match the order, money arriving
  after the order expired or failed (the charge is recorded, nothing is granted; refund it), and disputes.
  Line results never clear it; the order stays `attention` until a person handles it.

## 7. The wallet

The platform's one coin ledger, moved from Baldosa with its rules intact
([ADR-0013](../../docs/adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md),
[ADR-0026](../../docs/adr/0026-platform-wallet.md)): double entry, integer amounts, trigger-maintained balances, no
negative member balance, append-only, one idempotency key per transfer.

| Account | Kind |
|---|---|
| `mint` | Source of every coin (grants, vouchers, welcome, coin products) |
| `revenue` | Coins spent (apps' captures, coin purchases in the store) |
| `holds` | Coins reserved by an app, not yet captured or released |
| one per member | Spendable balance |

Transfer kinds: `welcome`, `grant`, `voucher`, `purchase` (coin product bought with money: mint → member),
`spend` (store coin price: member → revenue), `hold`, `capture`, `release`, `refund`, `reversal`,
`migration`.

**Spending from an app** (internal API, HMAC-signed with the subscriber secret):

```
POST /internal/wallet/holds      {user_id, amount, idempotency_key, memo}  → {hold_id, expires_at} | 402 insufficient_funds
POST /internal/wallet/holds/{id}/capture                                   → captured (idempotent)
POST /internal/wallet/holds/{id}/release                                   → released (idempotent)
GET  /internal/wallet/users/{id}                                           → {balance}
```

Baldosa renting a tile: place a hold → in Baldosa's transaction write the rental with `hold_id` and a
"capture" outbox row → commit → its outbox worker captures. If the transaction fails it releases. Holds
not captured within `limits.wallet.hold_ttl_secs` are released by the store (a delayed `wallet.hold.expire`
message published with the hold); Baldosa's outbox retries every
few seconds, far inside that window, and a capture of an already-released hold fails loudly into Baldosa's
admin attention list rather than giving a free tile silently.

Vouchers live only in the wallet (Baldosa has none since ADR-0028); admin grants and the welcome bonus are
app grants. Screens: `/store/wallet` (balance, history, redeem a voucher). Baldosa's `/wallet` links there and
shows the balance from the internal API. Redeeming is rate-limited per member and per client address ([Limits](../../tiles/docs/limits.md) §7).

**Inside Baldosa** ([ADR-0066](../../docs/adr/0066-coins-inside-an-app-and-asking-for-them.md), `src/ui/coins.rs`). The gateway's `coins_screens` sends Baldosa's
`/v1/ui/screens/coins…` and `coins.*` actions here, under `/v1/mounts/tiles/…`, with permissions `tiles.coins.*`:

| Route or action | What |
|---|---|
| `/coins` | The balance, the two ways to more, and the history: a hold's or grant's memo, or "Code SPRING30" |
| `/coins/code?code=`, `coins.redeem` | One field. `baldosa.app/code/SPRING30` opens it filled in. A code that gives nothing says why: unknown, used by them, ended on a day, or all used |
| `/coins/added?code=` | What the code gave, only for whoever redeemed it |
| `/coins/ask`, `coins.ask` | "Ask for coins": what it is for (`limits.wallet.request_chars`), one open at a time, `requests_per_window` in `request_window_days` |

A request (`coin_requests`, `src/wallet/requests.rs`) publishes `store.coins.asked` and sends `store.coins-asked` to everyone with the role
`coins.alert_role`. They answer at `/admin/wallet/requests` with one of `coins.request_amounts` or none, and a line: a `grant`, `store.coins.answered`, and
`store.coins-given` or `store.coins-declined` to the person. An erased person's requests are deleted.

## 8. Screens

| Route | Who | Shows |
|---|---|---|
| `/` | everyone | Plans, each with its headline products |
| `/plans/{slug}` | everyone | The plan's products: name, the app's display lines, prices, **Buy** |
| `/products/{sku}` | everyone | One product; choose a price (USD or coins), consent to immediate supply, **Pay** |
| `/orders` | member | Order history, newest first |
| `/orders/{id}` | member | State, payment, each grant's state, invoice and credit notes, "Back to Baldosa" (`return`) |
| `/invoices/{id}` | member (own), admin | Printable invoice or credit note |
| `/wallet` | member | Balance and coin history; redeem a voucher |
| `/checkout/dev/{order}` | dev only | The dev payment provider's *Pay* / *Fail* page |

Plan and product links carry `?return=/<app path>` through to the order, whose page offers "Back to the
app". Clients that are not on the web (`Baldosa-Client` platform other than `web`) see prices but no **Pay**,
and the buy actions refuse them (`web_only`). Products whose grant types are not all sellable (app removed
or not answering), archived, or outside their active window show why instead of **Pay**.

## 9. Permissions (ADR-0023)

Member (`[roles.member]`): `store.shop.checkout`, `store.shop.buy_with_coins`, `store.wallet.voucher.redeem`.
Admin: `store.admin.view`, `store.admin.product.save`, `store.admin.product.archive`, `store.admin.plan.save`,
`store.admin.order.refund`, `store.admin.order.replay`, `store.admin.wallet.grant`,
`store.admin.voucher.create`, `store.admin.voucher.disable`, `store.admin.request.give`, `store.admin.request.decline`. Mounted in Baldosa: `tiles.coins.redeem`, `tiles.coins.ask`. New role `store.admin` = `store.admin.*`;
a later `store.support` could hold only `view` and `order.replay`. The bus's own screens and actions are
the bus app's (`bus.admin.*`, [Bus §4](../../bus/docs/bus.md#4-seeing-what-happens)), not the store's.

Exceptions to `store.<action id>` (`ui::permission_for`): the dev provider's `checkout.dev.pay` / `.fail`
need `store.shop.checkout`; searches that only navigate (`admin.orders.filter`, `admin.accounts.find`)
need `store.admin.view`.

## 10. Admin

One section, **Store** (an app has one section on the admin site, ADR-0024), with the shop's entries
and the wallet's:

| Group | Entries |
|---|---|
| Shop | Overview (sales today / 30 days **per currency charged**, plus settled totals in the account's currency; amounts in different currencies are never added together), orders needing attention, dead deliveries, subscriber health), Plans, Products (list, revisions; read-only when they come from the repository (§3.2), else the **JSON editor** with schema errors and archive), Orders (search by email / id; detail with its correlation id for the Bus section's timeline; refund; replay a grant), Invoices. The store's dead deliveries are counted on the overview; they are retried in the admin site's Bus section ([Bus §4](../../bus/docs/bus.md#4-seeing-what-happens), filtered by app `store`) |
| Wallet | Overview (coins issued, held, spent; ledger check), Accounts (a person's balance and history; grant coins with memo), Asked for coins, Codes (vouchers: "Make a code" says what it can cost at most and copies a link), Holds. `/admin/waiting` is who waits, for Baldosa's "Today" ([ADR-0072](../../docs/adr/0072-admin-screens-lead-to-other-apps.md)) |

Refunds arrive with phase 2; the order screen already replays stuck grants.

## 11. Data (database `store`)

| Table | Holds |
|---|---|
| `people` | Who people are (email, name, picture, status), a cache kept by `store.people` from identity's events and by people's own writes (a checkout writes the buyer's row), for orders, invoices, accounts and the audit log. The store keeps no users table; checkouts by one person serialise on an advisory lock ([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)) |
| `plans`, `products`, `product_revisions` | Catalogue; a revision is the validated JSON, its hash and the app displays |
| `orders`, `order_lines` | One order per purchase (no basket), its revision, price (`currency` text, `amount` bigint minor units), provider ref; one line per grant with its state |
| `payments` | Provider payments and refunds with charged currency + amount and settled currency + amount + fee (raw webhook events are `stripe.event` bus messages) |
| `invoices`, `invoice_counters` | Invoices and credit notes (immutable), gapless numbers per year |
| schema `bus` | Messages, deliveries, attempts, schedules ([Bus §5](../../bus/docs/bus.md#5-tables-schema-bus)) |
| `wallet_accounts`, `wallet_transfers`, `wallet_postings`, `wallet_holds` | The ledger (Baldosa's schema, prefixed) |
| `coin_requests` | Who asked for coins, in which app, what for, and the answer (§7) |
| `vouchers`, `voucher_redemptions` | Moved from Baldosa. Found by `code_hash` (SHA-256 of the code normalised as Baldosa does); imported vouchers keep only the hash, imported redemptions have no store transfer |
| `action_idempotency`, `audit_log` | As in every app |

## 12. Configuration

```toml
[payments]
provider = "dev"            # "dev" (refused in production) or "stripe"
currencies = ["usd", "eur", "gbp"]   # which of a product's prices may be offered; any ISO 4217 Stripe supports
default_currency = "usd"
country_currency = { GB = "gbp", DE = "eur", FR = "eur", JP = "jpy" }   # CF-IPCountry → preselected currency

[stripe]                    # store.stripe.secret_key, store.stripe.webhook_secret; test keys locally
secret_key = ""
webhook_secret = ""
invoice_creation = true
api_base = "https://api.stripe.com"   # a fake in tests
# Success and cancel URLs are built from the top-level `public_url` (https://baldosa.app/store).

[coins]
# Coins per major unit, as decimal strings (no floats near money). "coin": "auto:<currency>" =
# ceil(minor amount × factor / 10^exponent), computed once when the revision is saved and stored with it.
per_major_unit = { usd = "5", eur = "5.5", gbp = "6" }

[seller]
name = ""
address = []
email = ""
tax_id = ""

[limits]                    # all caps, tiles/docs/limits.md
# pending_orders_per_user, product_json_bytes, grants_per_product, quantity_max,
# events.timeout_secs (calls to apps), wallet.hold_ttl_secs, wallet.balance_max, admin_page_size, …
# [limits.stripe]: webhook_tolerance_secs, session_expires_secs, timeout_secs, reconcile_secs,
# reconcile_after_secs, reconcile_batch, event_retry_base_ms / _max_ms, event_max_attempts
```

### 12.1 When something is misconfigured

A misconfigured part never stops the store: the service starts, `healthz` answers, and only that part
fails when used. Each problem is logged once at start-up (`tracing::error!`) and listed under
**Configuration problems** on the admin Store overview (`Config::problems`).

| Problem | Effect |
|---|---|
| `server.internal_bind` not loopback; `server.bind` not loopback in production; invalid `[bus]` / `[limits.bus]` | **Refused at start-up** (security-critical, or nothing could run) |
| Dev provider in production; `stripe` without `secret_key` or `webhook_secret`; `limits.stripe.session_expires_secs` outside 1 800–86 400; no known currency in `[payments] currencies` | Payments off: product pages offer no money price ("unavailable right now"), `shop.checkout` answers `payments_unavailable`, the dev page and the reconciler are off, provider refunds fail with the reason. Coin purchases, the wallet and fulfilment work |
| Webhook secret empty | `POST /webhooks/stripe` answers `404` |
| A subscriber with a bad id or URL, an empty secret, or (production) a secret under 16 characters | That app only: never called, marked unhealthy (its products off sale), its grants wait on the bus, its calls to the internal API refused (`401`), its grant types refused when a product is saved. Other apps are unaffected |
| An unknown currency in `[payments] currencies` / `country_currency`; `default_currency` not listed | The unknown ones are dropped; the default becomes the first listed |
| A bad `[coins] per_major_unit` entry | Dropped: `"coin": "auto:<that currency>"` is refused when a product is saved |
| `[seller] name` empty in production | Invoices render with the seller details that exist |
| `[invoices]` prefix or digits invalid | `INV` / 6 used |
| Pretty logs in production | JSON used |
| Invalid Stripe retry settings | Clamped to safe values (5 s doubling to 10 min × 30) |

## 13. Seeds (`store seed`, local)

`store seed` applies the repository's catalogue (§3.2), so local development sells what production sells.
Today's `store/catalogue.json`:

| Plan | SKU | Price | Grants |
|---|---|---|---|
| Baldosa tiles | `tile-1` | 4.00 USD, 3.80 EUR or auto | `tiles.tile_pass × 1 {days: 30}` |
| Baldosa tiles | `tiles-3-renew-2` | 10.00 USD, 9.50 EUR, 8.00 GBP or auto | `tiles.tile_pass × 3 {days: 30}`, `tiles.renewal_pass × 2 {days: 30}` |
| Coins | `coins-100` | 20.00 USD, 19.00 EUR | `wallet.coins × 100` |
| Coins | `coins-550` | 100.00 USD, 95.00 EUR | `wallet.coins × 550` |

## 14. What each app adds to take part

1. An internal listener route set under `/internal/store`: `grant-types` and `grants/describe` (verify the
   signature).
2. A bus subscription on `store.grant.*` that applies its own grant types idempotently by `grant_id` and
   answers on `<app>.grant.result` (`applied` / `rejected` / `revoked` / `not_revocable`), or retries
   ([contract](store-contract.md#grants-on-the-bus)).
3. Its own state and screens for what it grants (Baldosa: passes balance; "use a pass" on rent and renew).
4. A `[subscribers.<id>]` block in the store's config (with `app`, its name on the bus) and the secret on
   both sides.

Nothing else changes in the store. Removing an app: delete its block; its products go off sale, its
unanswered grants wait (or are dead-lettered) and its history stays.

**Baldosa** (first subscriber, phase 1 built 2026-12-12): `tiles.tile_pass {days}` and
`tiles.renewal_pass {days}`, kept as per-user pass lots (`pass_grants`, a small ledger of its own, keyed by
`grant_id`); rent and renew screens offer "Use a tile pass (2 left)" / "Use a renewal pass" next to paying
with coins (`pay_with: "pass"` on `rental.create` / `rental.renew`, no new permission); the wallet shows
"Your passes" and, on the web, "Buy passes" (`/store/plans/tiles-passes?return=/tiles/wallet`); revoke
takes back unused passes and reports `used`. Internal listener `127.0.0.1:8090` (`[store]`,
`tiles.store.internal_listen`, `tiles.store.secret`). A grant for a user Baldosa has never seen
creates the user from identity's profile first (identity unreachable → `409`). An empty
`tiles.store.secret` switches the link off (no listener, no "Buy passes"); a misconfigured link or wallet
(weak secret in production, a non-loopback listener, bad URLs or caps, a capture budget longer than the hold
TTL) never stops Baldosa: it is logged at start-up and listed on `/admin/wallet`, the listener stays off,
and only coin payments, balances and grants fail (`wallet_unavailable`). Details:
[Coins §8](../../tiles/docs/coins-and-rentals.md#8-passes-from-the-store). Phase 2 (built 2026-12-12): rentals through holds, welcome bonus and admin grants as app grants, vouchers in
the store, balances from the wallet ([Coins §6.1](../../tiles/docs/coins-and-rentals.md#61-paying-from-the-platform-wallet)).
Baldosa's own ledger is retired ([ADR-0028](../../docs/adr/0028-baldosa-local-ledger-retired.md)); a database that held
coins moves them first ([Platform runbook §7](../../platform/docs/runbooks/platform.md)).
**Tasks** later: e.g. `todos.plan {plan, days}` extending a Plus period, with limits per tier in its
config. The store needs no change for it.

## 15. Build order

1. **Built 2026-12-12.** **Bus crate** ([Bus](../../bus/docs/bus.md)), then the **store + wallet service**: catalogue and revisions, dev
   provider, coin purchases, orders and history, the bus flow with deliveries and dead letters, wallet (empty ledger), admin sections, seeds. `wallet.coins`
   grants applied locally.
2. **Built 2026-12-12.** **Stripe** (test mode locally with `stripe listen`): Checkout, webhook, reconciler,
   invoices and credit notes, refunds.
3. **Built 2026-12-12.** **Baldosa as first subscriber**: passes, "use a pass"; then the **ledger move** (migrate accounts,
   transfers and vouchers into the wallet, rentals through holds, Baldosa's ledger tables retired). Coin
   products are not deployed to production before this step, so nobody ever has two balances.
4. Later: subscriptions (recurring prices, `subscription.*` events), Stripe Tax, Tasks tiers, buying from
   inside other apps' screens with a store `embed` once BUI can embed across APIs.

## 16. Open questions

- Which settlement currency (or currencies) the Stripe account keeps balances in; with one, foreign
  charges are converted by Stripe at its rate and fee, which the settled amount records.
- Seller identity and tax: the owner's country, VAT registration, whether to switch on Stripe Tax.
- Do bought coins expire or become refundable under consumer law once sold for money (ADR-0010)?
- Exact free/paid split for Tasks, if any.
- Should members see a pass's or coin pack's grants in the app that owns them only, or also in the store's
  order page (today: both — the store shows the app's display snapshot and the line's state).
