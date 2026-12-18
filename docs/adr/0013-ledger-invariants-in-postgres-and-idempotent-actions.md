# ADR-0013 · Ledger invariants enforced by Postgres, and idempotent UI actions

- **Status:** Accepted; Baldosa's own ledger superseded by [ADR-0028](0028-baldosa-local-ledger-retired.md)
- **Date:** 2026-11-30

## Context

ADR-0004 asks for a double-entry ledger with integer amounts and idempotent transfers, and
[Data model §2](../../tiles/docs/data-model.md#2-key-constraints) wants the money invariants held by the database. Two
questions were open: who keeps `accounts.balance` equal to the postings (the application, per the original
note, or the database), and how "same key, same request" is detected — both for coin movements and for every
other `call` / `submit` that [SDUI §4.3](../../bui/docs/server-driven-ui.md#43-actions) says carries an idempotency key.

## Decision

1. **Balances are maintained by Postgres.** An `AFTER INSERT` trigger on `postings` adds each amount to its
   account's balance; a guard trigger refuses any other change to `accounts.balance` (and to an account's
   kind or owner); accounts start at zero. Transfers need ≥ 2 non-zero postings summing to zero (deferred
   constraint triggers), member balances are `CHECK (balance >= 0)`, and transfers, postings, redemptions and
   the audit log are append-only (no `UPDATE`, `DELETE` or `TRUNCATE`). Postings can only be inserted in the
   transaction that created their transfer (its `created_at` must equal `now()`; migration 0012), so a
   committed transfer cannot gain a balanced pair of postings later.
2. **One transfer path.** Application code moves coins only through `tiles::ledger::transfer`, which
   locks both accounts `FOR UPDATE` in id order, checks the flow and the new balances with the pure rules in
   `tiles_core::ledger` (no overdraft, `limits.coins.member_balance_max`, checked arithmetic), and inserts the
   transfer with `ON CONFLICT (idempotency_key) DO NOTHING`.
3. **Ledger idempotency.** `transfers.idempotency_key` is unique and namespaced by the caller
   (`grant:{actor}:{client key}`, `voucher:{voucher}:{user}`, `welcome:{user}`); `transfers.request_hash` is the
   SHA-256 of the canonical request. The same key with the same request returns the earlier transfer; with a
   different request it is refused.
4. **Every UI action is idempotent.** `action_idempotency (user_id, action_id, key)` stores the request hash
   and the `ActionResult`. The first request claims the key, runs, and stores its result; a retry with the
   same body replays it; a different body gets `idempotency_key_reused`; a retry while the first still runs
   gets `request_in_progress`. Transport failures release the claim. Each claim carries a fresh `claim_id`
   (also on takeover of a claim abandoned for `limits.api.idempotency_claim_secs`), and storing or releasing
   only touches the row while it still holds that id, so a stalled first request cannot clobber its successor. Records live
   `limits.api.idempotency_ttl_secs` and are swept by `serve`. Coin movements additionally need the header
   (400 without it), and keep the ledger's own key as defence in depth.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Application updates `accounts.balance` (original note) | Fewer triggers | Any code path (or psql session) can drift a balance from its postings |
| No materialised balance; sum postings on read | Nothing to drift | O(history) reads and no row to lock for overdraft checks |
| `SERIALIZABLE` transactions instead of row locks | No lock ordering to think about | Retries on every conflict, hot mint account would abort often |
| Idempotency only inside the ledger | Smaller | Non-coin actions (`session.revoke`, `admin.voucher.create`) would still double-apply or answer differently on a retry |

## Consequences

- `check-ledger` mostly finds operator damage (triggers disabled by hand); it still verifies everything.
- Every grant and voucher redemption locks the mint row: issuance is serialised. Fine at hobby scale.
- A user who ever held coins cannot be hard-deleted (`accounts.user_id … ON DELETE RESTRICT`); account deletion
  for such users needs an anonymisation procedure (not built yet).
- Action results are stored per user for a day; they contain only what the user was shown.
