# ADR-0028 · Baldosa's own coin ledger and vouchers are retired

- **Status:** Accepted
- **Date:** 2026-12-12

## Context

Completes [ADR-0026](0026-platform-wallet.md) and supersedes the Baldosa-ledger parts of
[ADR-0013](0013-ledger-invariants-in-postgres-and-idempotent-actions.md) and the in-app ledger of
[ADR-0004](0004-closed-loop-coins.md).

ADR-0026 moved coins to one platform wallet next to the store, behind a switch (`store.wallet = local | store`)
and a one-off `baldosa tiles admin migrate-ledger`, with Baldosa's ledger tables to be retired "after a few weeks".
Meanwhile Baldosa still showed its own vouchers, voucher admin and coin history, so the same feature existed
twice. The owner's call: vouchers are a store feature, and everything coin-related in Baldosa uses the store —
no leftovers, no local mode.

## Decision

1. The platform wallet is Baldosa's only coin ledger. Baldosa has no accounts, transfers, postings, vouchers
   or balances of its own, and no `store.wallet` switch.
2. A rental or extension is paid with a **wallet hold** (hold → `wallet_holds` row + capture on the bus) or a
   **pass**. The database refuses a rental with neither (`rentals_paid`), and a hold with no coins
   (`rentals_coins_paid`).
3. Admin grants and the welcome bonus are app grants in the wallet (`POST /internal/wallet/grants`); admin
   grants are audited in Baldosa's `audit_log`.
4. Vouchers, coin history and balances are the store's (its `/wallet` screen and its admin's Wallet section).
   Baldosa's `/wallet` shows the wallet balance and passes and links to the store; its admin shows a member's
   balance and the wallet attention list.
5. Migration 0025 drops `accounts`, `transfers`, `postings`, `vouchers`, `voucher_redemptions` and
   `rentals.transfer_id`. It **refuses to run** while the ledger holds a transfer newer than the last
   successful `wallet.migrate` audit entry, so a database is only retired after `migrate-ledger` (run from the
   release before this one) moved it.
6. Removed: `baldosa tiles admin voucher …`, `check-ledger`, `migrate-ledger`; `voucher.redeem` and
   `admin.voucher.*` (and their permissions); `limits.coins` voucher caps and `member_balance_max`;
   `limits.rate.voucher_redeem_*`; `limits.store.import_batch_max`.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep local mode, hide Baldosa's voucher UI when `store.wallet = store` | Rollback stays one env var away; no migration ordering | Two ledgers and two voucher systems in the code for good; the duplication the owner wanted gone |
| Keep the tables read-only for history | Old coin history visible in Baldosa | The migration already moved the history into the wallet with original ids and times; a second copy drifts |
| Drop the tables with no guard | Simplest | A deploy before `migrate-ledger` would destroy unmigrated balances |

## Consequences

- One coin implementation; Baldosa's coin code is the hold/capture client and two grant calls.
- Without the store (`store.secret` empty or the store down), Baldosa cannot show balances, take coins or
  grant; passes and the wall keep working.
- Rollback to Baldosa's own ledger is gone: once 0025 ran, the old tables exist only in backups. Take a dump
  before deploying.
- Deploy order matters for a database with ledger data: the release before this one, `migrate-ledger`, then
  this one. A dev database is reset (`just db-reset`).
- Seeded rentals are paid with seeded tile passes (no store needed to seed).
- The store's import endpoints (`/internal/wallet/import`, `/import-vouchers`) stay for now; nothing in Baldosa
  calls them any more.
