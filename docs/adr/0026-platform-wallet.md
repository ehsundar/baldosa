# ADR-0026 · One platform coin wallet, next to the store

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Supersedes, in part, [ADR-0004](0004-closed-loop-coins.md): coins stay closed-loop (no cash-out, no exchange,
no transfers between members), but they can now be **bought** and they stop being Baldosa's own.

Coins live in Baldosa's database today: a double-entry ledger whose invariants Postgres enforces
([ADR-0013](0013-ledger-invariants-in-postgres-and-idempotent-actions.md)), and rentals are paid in the same
transaction that writes them. The store ([ADR-0025](0025-store-service-and-grant-events.md)) sells coin packs
and may price products in coins; the owner chose one platform wallet over Baldosa-only coins, and one service
with two modules over two services.

## Decision

1. The wallet is a module of the store service, in the store's database: Baldosa's ledger schema and rules
   (accounts, transfers, postings, trigger-maintained balances, no negative member balance, idempotency keys),
   plus a `holds` system account.
2. Coin packs credit the wallet in the same transaction that marks the order paid; coin prices debit it in the
   same transaction that creates the order.
3. Other apps spend through an internal, signed API: **hold → capture / release**. Holds expire after
   `limits.wallet.hold_ttl_secs` if not captured. An app records the hold with its own write and captures from
   its own outbox.
4. Vouchers, admin grants and the welcome bonus move to the wallet. Baldosa's accounts, transfers and voucher
   redemptions are migrated with their history (`migration` transfers keep the original ids, kinds and times),
   checked with a ledger check on both sides, and Baldosa's ledger tables are retired.
5. Coin products are not sold in production until the migration is done, so nobody has two balances.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep coins in Baldosa; the store credits them through Baldosa's API | Rentals stay one transaction; least work | Coins are Baldosa-only; the store depends on one app that may go |
| Wallet as its own service | Clean boundary | Coin purchases and coin prices become cross-service; one more process and database |
| A balance column per app, no shared ledger | Trivial | No audit trail, no reconciliation, no shared currency |

## Consequences

- Any app can price things in coins without its own ledger.
- Baldosa loses single-transaction payment for rentals; the hold/capture pattern and its failure cases
  (crash between commit and capture) need careful tests, and a capture after expiry must surface to the admin.
- The migration touches live balances: it needs a rehearsal on a production copy and a ledger check before and
  after.
- `tiles/docs/coins-and-rentals.md` and `tiles/docs/data-model.md` must be rewritten when this is built.
