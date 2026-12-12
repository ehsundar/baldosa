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
- Guessing is slowed, not prevented: unknown, malformed, disabled, expired and used-up codes all get the same
  answer ("That code is not valid or can no longer be redeemed."), the real reason is only logged; "already
  redeemed" is shown only to the member who redeemed it. Attempts are rate-limited per member
  (`limits.rate.voucher_redeem_per_user`, 20 / hour) **and** per client address
  (`limits.rate.voucher_redeem_per_ip`, 60 / hour; IPv6 by `/64`), so extra accounts from one place do not buy
  extra guesses; over a limit the action answers `429 rate_limited` with `Retry-After`. The client address is
  `CF-Connecting-IP` only when `server.trust_cf_connecting_ip` is set (production, where every request comes
  through the Cloudflare Tunnel), else the peer address. A retry answered from the stored action result
  ([API §3](06-api.md#3-ui-api-server-driven-ui)) is not counted: it reveals nothing new. Generated codes
  carry about 25 bits (64 × 64 words × 10 000), so a long-lived, many-use voucher should be disabled once it
  has served its purpose.
- Admin creation is idempotent per key and terms: a retry with the same `Idempotency-Key` and the same terms
  returns the first voucher; the same key with other terms is refused (`idempotency_key_reused`). Generated
  codes (`WORD-WORD-NNNN`, 10–18 characters) must fit `limits.coins.voucher_code_min..max`, which
  `Config::validate` checks at start-up.

## 5. Pricing

Configurable server-side (env/config file), returned by `GET /v1/config` so clients never hard-code it.

```
price(days) = PRICE_PER_DAY × days            # v1: no discount(days) factor
```

| Parameter | Default |
|---|---|
| `PRICE_PER_DAY` (`pricing.coins_per_day`) | 1 coin |
| Durations offered (`pricing.durations_days`) | 7, 30, 60 days (each at most `limits.rentals.max_paid_ahead_days`) |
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
- The **sweeper** (every minute, a [bus](21-bus.md) schedule) moves `active → grace` when the paid period ends (republishing the listing and
  bumping its chunk) and `grace → expired` when the blocking period has passed. Reads never rely on the
  sweeper for correctness: "is visible" is always evaluated as `now() < end AND moderation = 'visible'` —
  the sweeper only keeps chunk caches fresh.
- Renting an empty tile: coordinates are canonicalised, checked to be inside bounds, then the transfer and
  rental are inserted in a single transaction. Constraint violations map to API errors:
  `insufficient_funds` (402) and `tile_taken` (409).

**As built (M4).** `baldosa_api::rentals` (`create`, `renew`, `sweep`) over the pure rules in
`baldosa_core::rentals`:

- Rows carry `status` `active → grace → expired` (plus `cancelled`); the sweeper moves `active` to `grace`
  when the paid period ends (republishing the listing so its chunk drops the tile and its objects are
  unpublished: the listing is **archived**, not moderated) and `grace` to `expired` when the blocking
  period ends. It is the handler of topic `rentals.sweep`, which the bus schedule `rentals-sweep` publishes
  every `sweeper.interval_secs` (60) while `serve` runs (`baldosa_api::jobs`; runs, retries and failures in
  the admin's Bus screens), and runs by hand with `baldosa admin sweep`.
- Rent and renew lock the revenue and member accounts first (id order, like every transfer), so a member's
  rentals serialise and the active-rentals cap holds; then they check the tile, the caps and the balance,
  pay through `ledger::transfer` and write the rental. A concurrent rent of the same tile fails on the
  `EXCLUDE` and rolls back with its payment: exactly one winner, the loser is not charged.
- **Lock order** everywhere: member wallet (accounts in id order), then listings (id order), then rentals.
  `listing.save` and `rental.renew` look up the rental's listing without a lock, lock it, then lock the rental
  and re-check; the sweeper reads its candidates without locks and moves each ended rental in its own
  transaction (listing, then the rental with `SKIP LOCKED`, re-checked); `grace → expired` uses `SKIP LOCKED`
  too. Busy or changed rentals wait for the next pass. `listing.save` and `rental.renew` are retried up to
  `database.deadlock_retries` times if Postgres still picks them as a deadlock victim (40P01).
- **Renewal** extends from the paid end while active; in the grace window it extends **from now**, so the
  renter does not pay for days the tile was off the wall. The new end may lie at most
  `limits.rentals.max_paid_ahead_days` (default 60) after now, and so may the end of a new purchase; the
  buy and extend screens only offer durations that fit; durations must be in `pricing.durations_days` and at most
  `limits.rentals.max_days`. Only the renter may renew; an expired rental cannot be renewed. Renewing from
  the grace window puts the tile back on the wall, so it is refused (`rental_limit`) when the member already
  has `limits.rentals.active_per_user` paid rentals running.
- A new rental may show an **archived** listing at once (`listing_id`); otherwise the renter sets one up
  in `/listing/edit?rental={id}`. A listing still attached to a rental in its grace window moves to the new
  tile.
- In the UI, too little coin is an `invalid` result on the `days` field (with the shortfall in the
  banner); a taken tile is `error` `tile_taken`. Retries with the same `Idempotency-Key` replay (action
  record, and the ledger key `rent:{user}:{key}` / `renew:{user}:{key}`).
- Admin cancellation with refund (`admin.rental.cancel`, `refund` transfers) is not built yet.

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
