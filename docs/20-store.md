# 20 · Store and wallet

> **Status: proposed design (2026-12-12).** Nothing here is built yet. Decisions:
> [ADR-0025](adr/0025-store-service-and-grant-events.md) (the store, its events and Stripe),
> [ADR-0026](adr/0026-platform-wallet.md) (one platform coin wallet, next to the store),
> [ADR-0027](adr/0027-postgres-bus.md) (the Postgres bus that carries payments and fulfilment).

**Summary.** The store is a platform service at `https://ehsandar.dev/store/` that sells **digital
products** for every app, for money in any currency (Stripe) or for coins. It owns everything about a sale: the catalogue,
orders, payments, invoices, refunds, history and, later, subscriptions. It does **not** know what a product
*means*. A product is a price plus a list of **grants**, small JSON payloads addressed to an app
(`baldosa.tile_pass × 3`). When an order is paid the store **publishes grant events**; the app that owns
the grant type subscribes, turns the JSON into something real (passes, a plan, a feature) and answers with
an acknowledgement. Payments and fulfilment run on the shared Postgres [bus](21-bus.md): deliveries are retried with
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
In-App Purchase for digital goods, [ADR-0010](adr/0010-future-monetisation-options.md)), so store screens
offer `buy` only to web clients (BUI capability filtering).

## 2. Pieces

```mermaid
flowchart LR
    b[Browser] --> gw[Caddy]
    gw -- /store/* --> web[/srv/www/store: static build/]
    gw -- /store/api/* → forward_auth --> st[store :8085]
    stripe[[Stripe]] -- webhook /store/api/webhooks/stripe --> gw
    st -- Checkout Sessions, refunds --> stripe
    st -- socket, peer --> pg[(PostgreSQL store)]
    st -- signed event deliveries --> ba[baldosa internal]
    st -- signed event deliveries --> fx[finexito internal]
    ba -- holds / capture / release --> st
```

| Piece | Where | What |
|---|---|---|
| Server | `store/server` → `/opt/store`, `store.service`, `127.0.0.1:8085` (public API) and `127.0.0.1:8086` (internal, never routed) | Modules `shop`, `wallet`, `subscribers`; BUI screens and actions; the Stripe webhook; the [bus](21-bus.md) runtime (handlers, deliveries to apps, schedules) |
| Web app | `store/web` → `/srv/www/store` | `createApp({ appId: 'store', nav: Shop, Orders, Wallet })` |
| Sign-in | identity, app id `store`, path `/store` | Browsing is public; buying, history and the wallet need sign-in |
| Data | host PostgreSQL, database `store` | `store/server/migrations/` |
| Admin | two sections on the admin site: **Store** and **Wallet** | §10 |

## 3. Catalogue

```mermaid
flowchart LR
    plan[Plan<br/>baldosa-tiles] --> p1[Product<br/>tiles-3-renew-2]
    p1 --> rev[Revision 3<br/>immutable JSON + app displays]
    rev --> price1[Price 10.00 USD]
    rev --> price2[Price 45 coins]
    rev --> g1[Grant baldosa.tile_pass × 3]
    rev --> g2[Grant baldosa.renewal_pass × 2]
```

- A **plan** groups products for one page (`/store/plans/baldosa-tiles`): slug, name, description (or a CMS
  fragment), order, visibility. Apps link straight to a plan, optionally with `?return=` (their own path).
- A **product** has a stable `sku` and a series of immutable **revisions**. Saving the JSON creates a new
  revision; orders point at the revision they were bought from, so history, invoices and refunds never change
  when a product is edited. Archiving a product hides it; nothing is ever deleted.
- **Prices** are a map from currency to amount: any ISO 4217 currency Stripe supports, plus `coin`. A
  product may list as many as it likes (10.00 USD, 9.50 EUR, 8.00 GBP, 1 500 JPY *or* 45 coins); there is
  no base currency and no conversion at sale time. Amounts are integers in the currency's **minor units**
  with the currency's own exponent (`usd` 2 → cents, `jpy` 0, `kwd` 3), taken from one table in
  `store-core` (`currency::exponent`), which also formats them. Unknown currencies are refused when the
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
  "plan": "baldosa-tiles",
  "name": "Starter pack",
  "description": "Three tiles for a month, and two extra months.",
  "prices": { "usd": 1000, "eur": 950, "gbp": 800, "jpy": 1500, "coin": "auto:usd" },
  "grants": [
    { "type": "baldosa.tile_pass", "quantity": 3, "params": { "days": 30 } },
    { "type": "baldosa.renewal_pass", "quantity": 2, "params": { "days": 30 } }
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
    S-->>U: open_url /store/api/checkout/{order}/go (trusted, 303 → Stripe)
    U->>P: pays
    P-->>U: back to /store/orders/{id} ("Confirming payment…", refreshes)
    P->>S: webhook checkout.session.completed (signed)
    S->>S: publish stripe.event (dedup by event id) → payments → payment.result → orders: paid, invoice → order.paid → fulfil → grant.issued × lines
    S-->>U: order page: paid; each grant pending → applied
```

- Payment providers sit behind a `PaymentProvider` trait: `stripe` (test keys locally, live in production)
  and `dev` (a local page with *Pay* and *Fail* buttons, refused in production, like dev sign-in), so the whole
  flow runs and is tested without Stripe.
- The webhook is the source of truth; the return page only shows the state. The webhook only checks the
  signature and publishes `stripe.event` (the bus's `dedup_key` is the Stripe event id, so a redelivery is a
  no-op) and answers 200; handling happens on the bus (§5.3). A **reconciler** (a bus schedule) asks Stripe
  about orders still pending after a few minutes (missed webhooks) and expires abandoned ones when their
  Checkout Session expires.
- **Currencies.** The Checkout Session is created in the currency the buyer chose, with the amount from the
  revision (`price_data`, no Stripe Price objects), so what they see in the store is what they pay. Stripe's
  Adaptive Pricing (Stripe converting one price into the buyer's currency) stays off: the order, the invoice
  and Stripe must agree on one amount.
- Every payment records two amounts: **charged** (currency and amount the buyer paid, which is the order's
  price) and **settled** (currency, amount and fee that reached the Stripe account, from the charge's balance
  transaction, filled in when Stripe reports it). A payment whose charged currency or amount differs from
  the order's is not accepted as payment for it: the order goes to `attention` and nothing is granted.
- `checkout.session.async_payment_succeeded / failed` are handled the same way for delayed methods.

### 4.2 With coins

`shop.buy_with_coins {sku}` is **one transaction** in the store's database: order, wallet transfer
`spend` (member → revenue, idempotent per order), order paid, and `order.paid` published in the same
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

The store talks to apps only through events. Nothing about Baldosa or Finexito is compiled into the store.

### 5.1 Subscriptions

Each app is registered in the store's config, not in code:

```toml
[subscribers.baldosa]
internal_url = "http://127.0.0.1:8090/internal/store"   # the app's internal listener
secret = ""          # HMAC key for deliveries and for the app's calls back (STORE_SUBSCRIBERS__BALDOSA__SECRET)
```

On start-up and every few minutes the store calls `GET {internal_url}/grant-types` and caches the answer:

```json
[{ "type": "baldosa.tile_pass", "name": "Tile pass", "unit": "pass",
   "revocable": true, "params_schema": { "type": "object", "required": ["days"],
     "properties": { "days": { "type": "integer", "minimum": 1, "maximum": 60 } } } }]
```

A type must start with the subscriber's id (`baldosa.`), so apps cannot claim each other's grants.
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

The store's work runs on the [bus](21-bus.md) in its own database: every payment result and every
fulfilment, coins included, is a message with deliveries and attempts, tied together by the order id as
`correlation_id`. "What happened to order X" is one timeline in the admin site.

```mermaid
flowchart LR
    wh[Stripe webhook<br/>store raw event] -->|stripe.event| pay[payments<br/>local]
    dev[dev provider] -->|payment.result| ord
    pay -->|payment.result| ord[orders<br/>local: order paid, invoice]
    coins[shop.buy_with_coins<br/>local: coin spend] -->|order.paid| fan
    ord -->|order.paid| fan[fulfil<br/>local: one grant.issued per line]
    fan -->|grant.issued| wal[wallet<br/>local: wallet.coins → transfer]
    fan -->|grant.issued| dlv[deliver.&lt;app&gt;<br/>remote: POST to the app]
    wal -->|grant.result| res[lines<br/>local: line state, order state]
    dlv -->|grant.result| res
    sch[schedule every 300 s] -->|stripe.reconcile| rec[reconcile<br/>remote: ask Stripe]
    rec -->|payment.result| ord
```

| Topic | Published by | Payload (besides the bus's ids) |
|---|---|---|
| `stripe.event` | the webhook, after checking the signature, with `dedup_key` = Stripe event id | the raw event |
| `payment.result` | `payments`, `reconcile`, the dev provider | `order_id`, `outcome` (`paid`, `failed`, `expired`), charged and settled amounts |
| `order.paid` | `orders` (money) or `shop.buy_with_coins` (coins) | `order_id`, `user_id` |
| `grant.issued` | `fulfil`, one per order line, `key` = user id | `grant_id`, `order_id`, `user_id`, `grant_type`, `quantity`, `params` |
| `grant.revoke_requested` | a refund, one per line | `grant_id`, `reason` |
| `grant.result` | `wallet` and each `deliver.<app>` | `grant_id`, `status`, `summary` / `reason` / `used` |
| `order.refunded` | refunds | order summary |
| `stripe.reconcile`, `wallet.expire_holds` | schedules | — |
| later `subscription.*` | subscriptions | `subscription_id`, period |

- **Local handlers** (`payments`, `orders`, `fulfil`, `wallet`, `lines`) run in the transaction that marks
  their delivery done, so a coin credit, the order turning paid or an invoice number is written exactly once,
  and still appears as a message, a delivery and an attempt.
- **`deliver.<app>`** is one subscription per subscriber, created from `[subscribers.*]` at start-up, on
  `grant.*`. It skips grant types that are not its app's, and posts the rest to
  `POST {internal_url}/events` with `Store-Signature: t=<unix>,v1=<HMAC-SHA256(secret, t.body)>` and the
  bus message id as `Idempotency-Key`. Ordered by user (`key`), back-off up to
  `limits.events.max_attempts` over about two days. The app answers:

  | Answer | Meaning | Delivery / line |
  |---|---|---|
  | `200 {"status":"applied","summary":"…"}` | Done (or already done: the app keys by `grant_id`) | done; line `applied` |
  | `200 {"status":"rejected","reason":"…"}` | Will never work (user suspended in the app, params no longer valid) | done; line `rejected`, order `attention` |
  | `200 {"status":"not_revocable","used":2}` | For `revoke_requested`: some or all was used | done; recorded on the refund |
  | `409`, `5xx`, timeout, network error | Try again | failed, back-off |

- A delivery that runs out of attempts is **dead**: its line shows `dead`, the order `attention`. The admin
  sees it on the Store overview and in the bus's dead letters, can **replay** it (same `grant_id`, so applying
  twice is impossible) or **refund** the order.
- Apps may also **pull** (`GET /internal/events?subscriber=baldosa&after=<cursor>`, the `grant.*` messages
  for their types) to rebuild their state or catch up after a long outage; the cursor is the message id.
- At-least-once delivery means apps **must** be idempotent per `grant_id`; the contract tests ship a fake
  store that delivers every event twice.

## 6. Invoices, receipts, refunds

- A paid **money** order gets an **invoice** with a gapless number per year (`EHS-2026-000042`, a locked
  counter row), the seller's details from `[seller]`, the buyer's name and email, the line(s) from the
  revision's display snapshot, amount and tax lines in the **currency charged** (formatted with its own
  exponent; the settled amount is not on the invoice) (none until Stripe Tax is switched on). It is
  immutable and rendered as a printable BUI screen (`/store/invoices/{id}`). Stripe's hosted invoice (from
  `invoice_creation`) is linked as well.
- A refund issues a **credit note** with its own number referencing the invoice.
- **Refunds** (admin, full or by amount) are always in the currency charged, never more than was charged
  less earlier refunds: Stripe refund → credit note → `grant.revoke_requested` per grant
  → coins taken back from the wallet when the balance allows (a shortfall is recorded, never forced
  negative) → the order shows what was revoked and what could not be. Refunds that Stripe reports itself
  (`charge.refunded`, disputes) go through the same path.
- Coin orders can be reversed by the admin (coins back, grants revoked); no credit note.

## 7. The wallet

The platform's one coin ledger, moved from Baldosa with its rules intact
([ADR-0013](adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md),
[ADR-0026](adr/0026-platform-wallet.md)): double entry, integer amounts, trigger-maintained balances, no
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

Vouchers and admin grants move to the wallet with the ledger. Screens: `/store/wallet` (balance, history,
redeem a voucher). Baldosa's `/wallet` links there and shows the balance from the internal API.

## 8. Screens

| Route | Who | Shows |
|---|---|---|
| `/` | everyone | Plans, each with its headline products |
| `/plans/{slug}` | everyone | The plan's products: name, the app's display lines, prices, **Buy** |
| `/products/{sku}` | everyone | One product; choose a price (USD or coins), consent to immediate supply, **Pay** |
| `/orders` | member | Order history, newest first |
| `/orders/{id}` | member | State, payment, each grant's state, invoice and credit notes, "Back to Baldosa" (`return`) |
| `/invoices/{id}` | member (own) | Printable invoice or credit note |
| `/wallet` | member | Balance and coin history; redeem a voucher |
| `/checkout/dev/{order}` | dev only | The dev payment provider's *Pay* / *Fail* page |

## 9. Permissions (ADR-0023)

Member (`[roles.member]`): `store.shop.checkout`, `store.shop.buy_with_coins`, `store.wallet.voucher.redeem`.
Admin: `store.admin.view`, `store.admin.product.save`, `store.admin.product.archive`, `store.admin.plan.save`,
`store.admin.order.refund`, `store.admin.bus.replay`, `store.admin.bus.skip`, `store.admin.bus.schedule`, `store.admin.wallet.grant`,
`store.admin.voucher.create`, `store.admin.voucher.disable`. New role `store.admin` = `store.admin.*`;
a later `store.support` could hold only `view` and `bus.replay`.

## 10. Admin

| Section | Entries |
|---|---|
| Store | Overview (sales today / 30 days **per currency charged**, plus settled totals in the account's currency; amounts in different currencies are never added together), orders needing attention, dead deliveries, subscriber health), Plans, Products (list, **JSON editor** with schema errors, revisions, archive), Orders (search by email / id; detail; refund; replay a grant), Invoices, Bus (the [bus admin screens](21-bus.md#4-seeing-what-happens): subscriptions, an order's timeline, dead letters, replay, schedules) |
| Wallet | Overview (coins issued, held, spent; ledger check), Accounts (a person's balance and history; grant coins with memo), Vouchers, Holds |

## 11. Data (database `store`)

| Table | Holds |
|---|---|
| `users` | Platform users seen (id, email, name for invoices) |
| `plans`, `products`, `product_revisions` | Catalogue; a revision is the validated JSON, its hash and the app displays |
| `orders`, `order_lines` | One order per purchase (no basket), its revision, price (`currency` text, `amount` bigint minor units), provider ref; one line per grant with its state |
| `payments` | Provider payments and refunds with charged currency + amount and settled currency + amount + fee (raw webhook events are `stripe.event` bus messages) |
| `invoices`, `invoice_counters` | Invoices and credit notes (immutable), gapless numbers per year |
| schema `bus` | Messages, deliveries, attempts, schedules ([Bus §5](21-bus.md#5-tables-schema-bus)) |
| `wallet_accounts`, `wallet_transfers`, `wallet_postings`, `wallet_holds` | The ledger (Baldosa's schema, prefixed) |
| `vouchers`, `voucher_redemptions` | Moved from Baldosa |
| `action_idempotency`, `audit_log` | As in every app |

## 12. Configuration

```toml
[payments]
provider = "dev"            # "dev" (refused in production) or "stripe"
currencies = ["usd", "eur", "gbp"]   # which of a product's prices may be offered; any ISO 4217 Stripe supports
default_currency = "usd"
country_currency = { GB = "gbp", DE = "eur", FR = "eur", JP = "jpy" }   # CF-IPCountry → preselected currency

[stripe]                    # STORE_STRIPE__SECRET_KEY, STORE_STRIPE__WEBHOOK_SECRET; test keys locally
secret_key = ""
webhook_secret = ""
invoice_creation = true

[coins]
# Coins per major unit, as decimal strings (no floats near money). "coin": "auto:<currency>" =
# ceil(minor amount × factor / 10^exponent), computed once when the revision is saved and stored with it.
per_major_unit = { usd = "5", eur = "5.5", gbp = "6" }

[seller]
name = ""
address = []
email = ""
tax_id = ""

[limits]                    # all caps, docs/14-limits.md
# pending_orders_per_user, product_json_bytes, grants_per_product, quantity_max, events.max_attempts,
# events.timeout_secs, wallet.hold_ttl_secs, wallet.balance_max, admin_page_size, …
```

## 13. Seeds (`store seed`, local)

| Plan | SKU | Price | Grants |
|---|---|---|---|
| Baldosa tiles | `tile-1` | 4.00 USD, 3.80 EUR or auto | `baldosa.tile_pass × 1 {days: 30}` |
| Baldosa tiles | `tiles-3-renew-2` | 10.00 USD, 9.50 EUR, 8.00 GBP or auto | `baldosa.tile_pass × 3 {days: 30}`, `baldosa.renewal_pass × 2 {days: 30}` |
| Coins | `coins-100` | 20.00 USD, 19.00 EUR | `wallet.coins × 100` |
| Coins | `coins-550` | 100.00 USD, 95.00 EUR | `wallet.coins × 550` |

## 14. What each app adds to take part

1. An internal listener route set under `/internal/store`: `grant-types`, `grants/describe`, `events`
   (verify the signature, apply idempotently by `grant_id`, answer `applied` / `rejected` / `retry`).
2. Its own state and screens for what it grants (Baldosa: passes balance; "use a pass" on rent and renew).
3. A `[subscribers.<id>]` block in the store's config and the secret on both sides.

Nothing else changes in the store. Removing an app: delete its block; its products go off sale, its
undelivered events wait (or are dead-lettered) and its history stays.

**Baldosa** (first subscriber): `baldosa.tile_pass {days}` and `baldosa.renewal_pass {days}`, kept as
per-user pass balances (a small ledger of its own, keyed by `grant_id`); rent and renew screens offer
"Use a pass (2 left)" next to paying with coins; revoke takes back unused passes.
**Finexito** later: e.g. `finexito.plan {plan, days}` extending a Plus period, with limits per tier in its
config. The store needs no change for it.

## 15. Build order

1. **Bus crate** ([Bus](21-bus.md)), then the **store + wallet service**: catalogue and revisions, dev
   provider, coin purchases, orders and history, the bus flow with deliveries and dead letters, wallet (empty ledger), admin sections, seeds. `wallet.coins`
   grants applied locally.
2. **Stripe** (test mode locally with `stripe listen`): Checkout, webhook, reconciler, invoices and credit
   notes, refunds.
3. **Baldosa as first subscriber**: passes, "use a pass"; then the **ledger move** (migrate accounts,
   transfers and vouchers into the wallet, rentals through holds, Baldosa's ledger tables retired). Coin
   products are not deployed to production before this step, so nobody ever has two balances.
4. Later: subscriptions (recurring prices, `subscription.*` events), Stripe Tax, Finexito tiers, buying from
   inside other apps' screens with a store `embed` once BUI can embed across APIs.

## 16. Open questions

- Which settlement currency (or currencies) the Stripe account keeps balances in; with one, foreign
  charges are converted by Stripe at its rate and fee, which the settled amount records.
- Seller identity and tax: the owner's country, VAT registration, whether to switch on Stripe Tax.
- Do bought coins expire or become refundable under consumer law once sold for money (ADR-0010)?
- Exact free/paid split for Finexito, if any.
- Should members see a pass's or coin pack's grants in the app that owns them only, or also in the store's
  order page (today: both — the store shows the app's display snapshot and the line's state).
