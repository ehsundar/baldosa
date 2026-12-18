# ADR-0025 · A platform store that sells grants and tells apps through events

- **Status:** Proposed
- **Date:** 2026-12-12

## Context

The owner wants to sell digital products across the platform: packs for Baldosa ("10 USD → 3 tile passes and
2 renewals"), coin packs ("20 USD → 100 coins"), later more time in Finexito and products for apps that do not
exist yet. Products are grouped in plans and shown per plan; a person buys one product at a time (no basket or
bundles yet). The store needs history, admin, invoices, refunds and, later, subscriptions.

The owner's framing: *the store remains, apps come and go.* Turning the bought JSON into something real, and
how it is displayed, is the target app's job; keeping track, refunding, invoicing and subscriptions are the
store's. Failed fulfilments must be handled, through a pub/sub-like interface rather than direct calls.

This picks Option A of [ADR-0010](0010-future-monetisation-options.md) (coin and product packages, Stripe on
the web). Stripe facts checked 2026-12-12: Checkout Sessions in `payment` mode can create a post-purchase
invoice (`invoice_creation[enabled]`), billed separately from Stripe Invoicing.

## Decision

1. A new service, `store/` (Rust, axum, hand-written SQL, database `store`, path `/store`, BUI screens), owns
   the catalogue, orders, payments, invoices, credit notes, refunds and the event log. The coin wallet lives in
   the same service ([ADR-0026](0026-platform-wallet.md)).
2. A **product** is a price list plus a list of **grants** `{type, quantity, params}`. Product definitions are
   JSON, edited in the admin site, stored as immutable revisions; orders point at a revision.
3. **Grant types belong to apps.** An app declares its types (name, JSON Schema for `params`, revocable) on
   its internal API and describes a grant for display; the store validates against the schema and keeps the
   description with the revision. Type names are prefixed with the app id. The store never interprets
   `params`; `wallet.*` is the store's own.
4. **Fulfilment is by events**, carried by the shared Postgres bus ([ADR-0027](0027-postgres-bus.md)):
   changes publish in the same transaction; every payment result and fulfilment, coins included, is a bus
   message; a subscription per app delivers to it (HMAC-signed, at least once, ordered per user, exponential back-off, then a dead
   letter the admin can replay). Apps apply idempotently by `grant_id` and answer `applied`, `rejected` or
   retry. Apps can also pull events by cursor.
5. Subscribers are configuration (`[subscribers.<id>]`), not code. A product is on sale only while every grant
   type it uses is declared by a healthy subscriber.
6. Money goes through a `PaymentProvider`: `stripe` (Checkout Sessions, webhook as the source of truth, a
   reconciler for missed webhooks) and `dev` (local only, refused in production). Products may also have a
   coin price, paid from the wallet in one transaction.
7. **Any currency.** A product lists explicit prices per ISO 4217 currency (integer minor units at the
   currency's own exponent) and optionally in coins; there is no base currency and no conversion at sale time.
   The buyer pays in the currency they chose; each payment records the amount charged and the amount settled
   (currency, amount, fee). Invoices and refunds use the currency charged; reports never add currencies.
8. The store issues its own numbered, immutable invoices and credit notes for money orders; Stripe's hosted
   invoice is linked, not relied on.
9. The store is web-only for buying: iOS clients get no buy buttons (App Store rules for digital goods).

Detail: [Store and wallet](../../store/docs/store.md).

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Each app sells its own products with Stripe | No new service | Stripe, invoices, refunds and history built per app; no single order history; dies with the app |
| Store calls apps synchronously to fulfil | Simple to follow | A slow or stopped app fails the payment flow; retries and dead letters reinvented ad hoc |
| A message broker (NATS, Redis streams, RabbitMQ) | Real pub/sub | Another process to run and back up on one VM; the outbox is still needed for atomicity |
| Store knows each app's products in code | Rich UI per product | Every new app or pack needs a store release — the opposite of "apps come and go" |
| One base price, converted per buyer (Stripe Adaptive Pricing or our own FX rates) | One number to maintain | Order, invoice and charge can disagree; prices drift with rates; harder refunds and reports |
| Stripe Products/Prices as the catalogue | Less to build | Grants and coin prices do not fit; catalogue tied to one provider |

## Consequences

- Adding a product for an existing grant type is a JSON paste; adding a grant type is a change in the app only.
- Apps must be idempotent and must verify signatures; the contract tests deliver every event twice.
- Fulfilment is eventually consistent: an order page shows "applying…" for a moment, and the admin has a dead
  letter list to watch.
- The store holds personal data for invoices (name, email) and must be in the backups and the privacy notice.
- Legal and tax questions (seller identity, VAT, withdrawal right for digital goods) must be settled before
  live keys are configured.
