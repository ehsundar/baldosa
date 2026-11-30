# 05 · Coins & rentals

**Summary.** Coins are a closed-loop internal unit: they enter the system only through the *mint*
(admin grants, vouchers, welcome bonus — later, purchases) and leave a member's wallet only by renting
tiles. They cannot be withdrawn, exchanged or (in v1) transferred between members. Every movement is a
balanced double-entry transfer. A rental reserves one tile for a period; it starts on payment and ends
automatically.

---

## 1. Why a closed-loop coin

- Lets the author gift value to friends **today**, without payment providers, KYC, VAT or refunds.
- Keeps the door open: adding Stripe (web) or Apple In-App Purchase (iOS) later is just another way to
  credit the mint → member transfer.
- Coins have **no cash value** and cannot leave the system. This is stated in the terms and the UI.
  (Not legal advice — revisit before ever selling coins for real money.)

See [ADR-0004](adr/0004-closed-loop-coins.md).

## 2. Accounts

| Account | Kind | Balance meaning |
|---|---|---|
| `mint` | system | Negative-allowed source of all coins. `−mint.balance` = total coins ever issued. |
| `revenue` | system | Sink for coins spent on rentals. |
| one per member | member | Spendable balance, never negative. |

Invariant: `Σ balances over all accounts = 0`.

## 3. Transfer kinds

| Kind | Postings | Trigger |
|---|---|---|
| `welcome` | mint −N, member +N | First sign-in (`coins.welcome_bonus`, default 0 = off — see product Q5) |
| `grant` | mint −N, member +N | Admin action, with memo |
| `voucher` | mint −N, member +N | Member redeems a code |
| `rent` | member −P, revenue +P | Rental created or renewed |
| `refund` | revenue −P, member +P | Admin cancels a rental, or a rental fails moderation |
| `purchase` *(later)* | mint −N, member +N | Verified Stripe / IAP payment |

Each transfer carries an **idempotency key** from the client (or a deterministic one, e.g.
`voucher:{voucher_id}:{user_id}`), so retries never double-credit or double-charge. Keys are namespaced
(`grant:{admin}:{client key}`, `welcome:{user}`) and stored with a hash of the request: the same key with the
same request returns the earlier transfer, with a different request it is refused. Every movement goes through
one path (`baldosa_api::ledger::transfer`) that locks both accounts in id order and checks the balances with
`baldosa_core::ledger`; see [ADR-0013](adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md).

```mermaid
flowchart LR
    mint[(mint)] -- grant / voucher / welcome --> member[(member wallet)]
    member -- rent --> revenue[(revenue)]
    revenue -- refund --> member
```

## 4. Vouchers

- Created by the admin: `code` (typed or generated), `amount`, `max_redemptions`, optional last day
  (the voucher works until the end of that day, UTC), optional admin-only note. Disabled at any time
  (`disabled_at`); never deleted.
- Codes are human-friendly (`WORD-WORD-NNNN`), case-insensitive, compared after normalisation (trim, upper
  case, runs of spaces / underscores / hyphens become one hyphen: `sol teja 4821` = `SOL-TEJA-4821`); stored
  normalised, `limits.coins.voucher_code_min..max` characters of `A-Z 0-9 -`.
- One redemption per member per voucher (primary key). A retry with the same `Idempotency-Key` answers like the
  first request; a new attempt says "already redeemed".
- Redemption is one transaction: lock voucher row → the member's earlier redemption → check disabled, expiry
  and count → transfer → insert redemption (a trigger increments the count; a `CHECK` caps it).
- Rate-limited per member (`limits.rate.voucher_redeem_per_user`, 20 / hour) to prevent guessing; over the
  limit the action answers `429 rate_limited` with `Retry-After`.

## 5. Pricing

Configurable server-side (env/config file), returned by `GET /v1/config` so clients never hard-code it.

```
price(days) = PRICE_PER_DAY × days            # v1: no discount(days) factor
```

| Parameter | Default |
|---|---|
| `PRICE_PER_DAY` (`pricing.coins_per_day`) | 10 coins |
| Durations offered (`pricing.durations_days`) | 7, 30, 90 days |
| `discount` | none in v1: flat rate (decision log, product Q2/Q3); the option stays open |
| Renewal grace (`pricing.grace_days`) | 3 days |

A distance-from-origin multiplier (`(0,0)` as "prime real estate") is a later option (product Q2).

## 6. Rental lifecycle

```mermaid
stateDiagram-v2
    [*] --> Active: rent (coins debited)
    Active --> Active: renew (period extended, coins debited)
    Active --> Grace: period ends
    Grace --> Active: owner renews within grace window
    Grace --> Expired: grace window ends
    Active --> Cancelled: admin cancels (optional refund)
    Expired --> [*]
    Cancelled --> [*]
```

| State | Tile shows listing? | Who can rent the tile? |
|---|---|---|
| Active | Yes | Nobody else |
| Grace (3 days, configurable) | No (shown as "expiring" in owner's view only) | Only the previous renter |
| Expired / Cancelled | No | Anyone |

Implementation notes:

- `period` is a `tstzrange [start, end)`. Renewal extends `end` (within one transaction with the debit).
- Grace is modelled as the rental's period still blocking the tile for others until `end + grace`;
  i.e. the overlap constraint uses `tstzrange(start, end + grace)` stored as a separate `blocking_period` column.
- The **sweeper** (every minute) flips `active → expired` for rows whose blocking period has passed and bumps the
  affected chunk versions. Reads never rely on the sweeper for correctness: "is visible" is always evaluated
  as `now() < end AND moderation = 'visible'` — the sweeper only keeps chunk caches fresh.
- Renting an empty tile: coordinates are canonicalised, checked to be inside bounds, then the transfer and
  rental are inserted in a single transaction. Constraint violations map to API errors:
  `insufficient_funds` (402) and `tile_taken` (409).

## 7. Admin powers

- Grant coins to any member, with mandatory memo.
- Create, list and disable vouchers.
- Cancel a rental with or without refund.
- Hide / unhide a listing (bumps chunk version).
- All admin actions are written to `audit_log`.

## 8. Later: real money (options only)

Nothing here is planned for v1. Options and constraints are logged in
[ADR-0010](adr/0010-future-monetisation-options.md): **coin packages** and/or **Telegram Stars**.

| Platform | Mechanism | Note |
|---|---|---|
| Web | Stripe Checkout → webhook → `purchase` transfer | Straightforward. |
| iOS | Apple In-App Purchase (consumable) → server verifies the transaction → `purchase` transfer | **Required by App Store rules** for digital goods sold inside the app; Stripe cannot be used for coins in the iOS app. Gifted/voucher coins are fine. |
| Telegram | Bot invoice in Stars (`XTR`) → `successful_payment` → `purchase` transfer or direct rental | Needs a Telegram bot and account linking |

## 9. Open questions

- Coin name and symbol (product Q1).
- Should members be able to gift coins to each other? Default: no (product Q6).
- Should listings expire silently, or should the owner get an email 3 days before? Default: email in v1.x.
