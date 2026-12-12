# 05 · Coins & rentals

**Summary.** Coins are a closed-loop internal unit: they enter the system only through the *mint*
(admin grants, vouchers, welcome bonus, coin packs from the store) and leave a member's wallet only by
spending them (renting tiles). They cannot be withdrawn, exchanged or transferred between members. Every
movement is a balanced double-entry transfer. A rental reserves one tile for a period; it starts on payment
and ends automatically.

**Two ledgers, one switch (ADR-0026).** Coins are moving from Baldosa's own ledger into the **platform
wallet** in the store ([Store](20-store.md) §7). `store.wallet` says which one pays:

| `store.wallet` | Balances, grants, welcome bonus | Rentals and renewals | Vouchers |
|---|---|---|---|
| `local` (default; production until the migration) | Baldosa's ledger (§2–§3) | one transaction with a `rent` transfer (§6) | Baldosa (§4) |
| `store` (after `baldosa admin migrate-ledger`) | the wallet's internal API | **hold → capture** (§6.1) | the store (`/store/wallet`, store admin) |

The migration and the switch are a runbook step ([Platform runbook](runbooks/platform.md), "Ledger
migration"). Baldosa's ledger tables stay until a later migration retires them; nothing writes to them in
`store` mode.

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

**In `store` mode** the wallet keeps the same rules (double entry, integer amounts, trigger-maintained
balances, no negative member balance, one idempotency key per transfer), adds a `holds` system account
and the kinds `hold`, `capture`, `release` (member → `holds` → `revenue`, or back) and `migration`.
Baldosa's credits become **app grants** (`POST /internal/wallet/grants`, `kind` `welcome` or `grant`): the
welcome bonus is a `wallet.grant` bus message written with the new user (key `welcome:{user}`), an admin
grant is a synchronous call keyed `grant:{admin}:{client key}` and audited in Baldosa once per wallet
transfer.

## 4. Vouchers

**In `store` mode vouchers belong to the store**: members redeem them at `/store/wallet` (Baldosa's wallet
screen links there), admins create and disable them in the store admin. Baldosa's `voucher.redeem`,
`admin.voucher.create` and `admin.voucher.disable` (and the CLI's `voucher create | disable`) answer
`vouchers_moved`. The migration copies every voucher with its redemptions; the store redeems an imported
code by `code_hash` (lowercase hex SHA-256 of the normalised code), so codes keep working. The rest of this
section is `local` mode.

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

### 6.1 Paying from the platform wallet (`store.wallet = "store"`)

Baldosa can no longer pay in the transaction that writes the rental, so a coin payment is a **hold** in the
wallet, captured after commit (ADR-0026 §3, [contract](20-store-contract.md) "App → store"). Prices and
every rental rule stay in Baldosa; pass payments (§8) are unchanged.

```mermaid
sequenceDiagram
    participant B as Baldosa (rental.create / rental.renew)
    participant W as Store wallet
    participant Bus as Baldosa's bus
    B->>B: replay? (wallet_holds by rent:/renew:{user}:{key})
    B->>B: unlocked checks: tile free, caps, renewable
    B->>W: POST /holds {user, price, key = {purpose}:{user}:{uuid}}
    W-->>B: hold_id, balance_after  (402 → "not enough coins")
    B->>B: one transaction: lock user row, re-check everything, rental (hold_id) + wallet_holds + wallet.capture message
    alt transaction fails or was a replay
        B->>W: POST /holds/{id}/release (else a wallet.release message)
    else committed
        B->>W: POST /holds/{id}/capture (inline, right after the commit)
        Bus->>W: fallback: POST /holds/{id}/capture (retries: limits.store.capture_*)
        W-->>Bus: captured → wallet_holds.status = captured
    end
```

- **Commit errors:** a hold is released only when its `wallet_holds` row is certainly absent; if the
  commit answered an error but went through, the hold is captured and the request answers the replay.
- **Replays** go by the action key (`rent:{user}:{key}` / `renew:{user}:{key}`, the namespace of a coin
  payment and of a pass use), recorded in `wallet_holds`; a retry answers the first rental and holds
  nothing. The store key is fresh per attempt, so a hold released after a failed attempt is never handed
  back to a later one.
- **Locks:** in place of the ledger accounts the transaction locks the member's `users` row, so a member's
  rentals still serialise (active cap); the rest of the lock order is unchanged.
- **Capture:** tried inline right after the commit; the `wallet.capture` message committed with the
  rental is the fallback (capturing twice is harmless), retried from 2 s doubling to 30 s for 12 attempts.
  The store releases a hold after `limits.wallet.hold_ttl_secs` (600 s), which Baldosa mirrors in
  `limits.store.hold_ttl_secs` (**both must agree**); a retry policy whose worst case (back-offs with
  jitter + attempts × `wallet_timeout_secs` + `capture_margin_secs`) does not fit inside it makes the store
  wallet unavailable (logged at start-up, listed on `/admin/wallet`; coin payments answer
  `wallet_unavailable`) rather than stopping Baldosa.
- **Crash between commit and capture:** the bus captures when it next runs, *if that is within the hold
  TTL*. A process down for longer (or a capture delivery that died without settling its hold: a lost
  lease, a handler timeout) finds the hold released: the `wallet-reconcile` schedule (every
  `limits.store.reconcile_secs`) looks for holds still `held` after the TTL plus margin, captures those the
  store still has and flags the rest as below.
- **Capture after expiry:** a capture answered `hold_released` (or `404`, or failing on its last attempt,
  or found by the reconcile) is never a silently free tile: the hold is marked `lost`, a `wallet_attention` row and an audit entry
  `wallet.capture_failed` are written, the delivery goes **dead** (Bus screens), and the error is logged
  as `WALLET ATTENTION`. The rental stays on the wall (the member did nothing wrong); the admin decides on
  `/admin/wallet` (ask the member to pay again, cancel the rental, or let it go) and resolves the row
  (`admin.wallet.resolve`).
- **Insufficient funds** (`402`) is the same field error on `days` as in `local` mode, with the wallet's
  balance; the wallet unreachable is `wallet_unavailable` (nothing charged, nothing written).
- **Balances** on the wallet, rent and admin user screens come from `GET /internal/wallet/users/{id}`; the
  wallet screen links to `/store/wallet` for history and vouchers (web clients only).

## 7. Admin powers

- Grant coins to any member, with mandatory memo (`store` mode: an app grant in the wallet).
- Create, list and disable vouchers (`store` mode: in the store admin; Baldosa's voucher screens show the
  pre-migration vouchers only).
- See and resolve rentals whose coins could not be collected (`/admin/wallet`).
- Cancel a rental with or without refund.
- Hide / unhide a listing (bumps chunk version).
- All admin actions are written to `audit_log`.

## 8. Passes from the store

Since 2026-12-12 Baldosa is the first subscriber of the platform store ([Store](20-store.md) §14, wire
contract in [20-store-contract.md](20-store-contract.md)). The store sells two grant types; this is phase 1:
coins stay in Baldosa's own ledger (the move to the store's wallet is phase 2).

| Grant type | One pass… |
|---|---|
| `baldosa.tile_pass {days}` | buys one free tile for **exactly** `days`, without coins |
| `baldosa.renewal_pass {days}` | extends one of the holder's tiles by **exactly** `days`, without coins |

- `days` is 1..=`limits.store.pass_days_max` (60, at most `max_days` and `max_paid_ahead_days`). It need
  not be one of `pricing.durations_days`: a pass is a product, not a price. A tile pass still obeys the
  active-rentals cap and the paid-ahead cap; a renewal pass obeys the renewal rules of §6 (from the end
  while paid, from now in the grace window, at most `max_paid_ahead_days` ahead), so a pass that would
  overshoot is refused and kept.
- **Passes do not expire.** Each grant is a lot (`pass_grants`, keyed by the store's `grant_id`, so applying
  a grant twice is impossible); using a pass takes one from the holder's oldest lot of that kind and length
  (`pass_uses`, one row per use, counted by a trigger; `used + revoked <= quantity` in the database).
- **Using a pass** is a payment choice on the existing actions: `rental.create {…, pay_with: "pass"}` and
  `rental.renew {…, pay_with: "pass"}` (`coins` is the default), so it needs no permission of its own. The
  pass use is written in the rental's transaction under the action's idempotency key
  (`rent:{user}:{key}` / `renew:{user}:{key}`, the namespace of the coin payment): a retry uses no
  second pass, and a key that paid with coins cannot be replayed with a pass or the other way round. A
  rental bought with a tile pass has no `rent` transfer and `price_paid = 0` (a deferred constraint trigger
  insists that such a rental has a tile-pass use); renewals with a pass add no coins to `price_paid`.
  Coins are never touched.
- **Screens:** the rent screen offers "Use a tile pass (2 left)" (free tile) or "Use a renewal pass" (own
  tile) next to paying with coins, listing only the lengths the caps allow; the wallet shows "Your passes"
  (count per kind and length) and, for web clients on an `https` origin only, "Buy passes", which opens
  `{store.public_path}/plans/{store.plan_slug}?return=/baldosa/wallet`. iOS gets no buy button (App Store
  rules on digital goods). Admins see a user's passes on `/admin/users/{id}`.
- **Store events** (`POST /internal/store/events` on the internal listener `store.internal_listen`, signed
  with `store.secret`):
  - `grant.issued` → `applied` (again for any redelivery of the same `grant_id`), or `rejected` for an
    unknown type, invalid params or quantity, or a user suspended in Baldosa. A user Baldosa has never seen
    is created from the identity service's profile (`GET /internal/users/{id}`) exactly as their first
    sign-in would, welcome bonus included; unknown to identity or not active there → `rejected`; identity
    unreachable → `409`, retried. Refusals are kept in `pass_grant_rejections`.
  - `grant.revoke_requested` → takes back every unused pass of the lot: `revoked` when none was used,
    else `not_revocable` with `used`. Repeating it takes nothing more and answers the same. A revoke of a
    grant Baldosa refused → `not_revocable`, `used: 0`; of a grant it has never heard of → `409` (its issue
    may still be on the way).
  - Any other topic → `skipped`.

## 9. Later: real money (options only)

Nothing here is planned for v1. Options and constraints are logged in
[ADR-0010](adr/0010-future-monetisation-options.md): **coin packages** and/or **Telegram Stars**.

| Platform | Mechanism | Note |
|---|---|---|
| Web | Stripe Checkout → webhook → `purchase` transfer | Straightforward. |
| iOS | Apple In-App Purchase (consumable) → server verifies the transaction → `purchase` transfer | **Required by App Store rules** for digital goods sold inside the app; Stripe cannot be used for coins in the iOS app. Gifted/voucher coins are fine. |
| Telegram | Bot invoice in Stars (`XTR`) → `successful_payment` → `purchase` transfer or direct rental | Needs a Telegram bot and account linking |

## 10. Open questions

- Coin name and symbol (product Q1).
- Should members be able to gift coins to each other? Default: no (product Q6).
- Should listings expire silently, or should the owner get an email 3 days before? Default: email in v1.x.
