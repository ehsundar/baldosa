# Coins & rentals

**Summary.** Coins are a closed-loop internal unit that lives in the **platform wallet**, next to the store
([Store](../../store/docs/store.md) §7, [ADR-0026](../../docs/adr/0026-platform-wallet.md)): they enter it only through the *mint*
(admin grants, vouchers, welcome bonus, coin packs from the store) and leave a member's wallet only by
spending them (renting tiles). They cannot be withdrawn, exchanged or transferred between members. Every
movement is a balanced double-entry transfer in the wallet. A rental reserves one tile for a period; it
starts on payment (coins or a pass) and ends automatically.

**Baldosa keeps no coins (ADR-0028).** Baldosa has no ledger, balances or vouchers of its own: it asks the
wallet's internal API for balances, pays rentals with a **hold → capture** (§6.1), and credits members with
app grants (§3). Vouchers and coin history are the store's (`/store/wallet`, the store admin's Wallet
section). Migration 0025 retired Baldosa's old ledger tables after `baldosa tiles admin migrate-ledger` (a
release before it) had moved them into the wallet.

---

## 1. Why a closed-loop coin

- Lets the author gift value to friends **today**, without payment providers, KYC, VAT or refunds.
- Keeps the door open: adding Stripe (web) or Apple In-App Purchase (iOS) later is just another way to
  credit the mint → member transfer.
- Coins have **no cash value** and cannot leave the system. This is stated in the terms and the UI.
  (Not legal advice — revisit before ever selling coins for real money.)

See [ADR-0004](../../docs/adr/0004-closed-loop-coins.md).

## 2. The wallet

The wallet ([Store](../../store/docs/store.md) §7) is a double-entry ledger with integer amounts, trigger-maintained
balances, no negative member balance and one idempotency key per transfer; its accounts are `mint`,
`revenue`, `holds` and one per member. Its rules are the store's to keep; Baldosa only:

- **checks what it asks for**: admin grants are `1..=limits.coins.admin_grant_max` coins with a memo of at
  most `limits.coins.memo_max` characters; the welcome bonus is `0..=admin_grant_max`;
- **holds** a rental's price before writing the rental and captures it after (§6.1);
- **reads** balances (`GET /internal/wallet/users/{id}`; 0 for an unknown user).

## 3. Grants

Baldosa's credits are **app grants** (`POST /internal/wallet/grants`, `kind` `welcome` or `grant`):

| Kind | When | Key |
|---|---|---|
| `welcome` | the member's first request (`coins.welcome_bonus`, **30**: one tile for 30 days; 0 = off). The wallet is asked before the new member's row is written, by each of the first requests, so the first screen already shows the coins. If the store does not answer within `limits.store.welcome_timeout_secs`, a `tiles.wallet.grant` bus message is written with the row instead | `welcome:{user}` |
| `grant` | an admin grant (UI or `baldosa tiles admin grant`), synchronous, audited in Baldosa's `audit_log` once per wallet transfer | `grant:{admin or cli}:{client key}` |

The store dedups by key, so a retried grant returns the first transfer and credits nothing more.

## 4. Vouchers

Vouchers belong to the store: members redeem them at `/store/wallet` (Baldosa's wallet screen links there
for web clients), admins create and disable them in the store admin (Wallet → Vouchers). Baldosa has no
voucher action, screen, command or table. Codes created in Baldosa before the move were imported with their
redemptions and keep working (the store finds them by `code_hash`).

## 5. Pricing

Configurable server-side (env/config file), returned by `GET /v1/config` so clients never hard-code it.

```
price(days) = PRICE_PER_DAY × days            # v1: no discount(days) factor
```

| Parameter | Default |
|---|---|
| `PRICE_PER_DAY` (`pricing.coins_per_day`) | 1 coin |
| Durations offered (`pricing.durations_days`) | 7, 14, 30 days, and what the coins reach when that is less; any whole number of days is accepted ([ADR-0065](../../docs/adr/0065-any-number-of-days-and-taking-a-tile-down.md)) |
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

- `period` is a `tstzrange [start, end)`. Renewal extends `end` (in the transaction that records the hold or
  the pass use).
- Grace is modelled as the rental's period still blocking the tile for others until `end + grace`;
  i.e. the overlap constraint uses `tstzrange(start, end + grace)` stored as a separate `blocking_period` column.
- While a picture is taken off the wall by us, the tile's days wait ([ADR-0068](../../docs/adr/0068-anyone-can-report-and-owners-are-told-why.md)): `paused_at` and `pause_secs` are set and both
  periods end `pause_max_days` later; when it is back, the part of that which was not used is taken off again. So a paused rental's end is not the true
  one, and screens never show it. No reminder goes out meanwhile.
- The **sweeper** (every minute, a [bus](../../bus/docs/bus.md) schedule) moves `active → grace` when the paid period ends (republishing the listing and
  bumping its chunk) and `grace → expired` when the blocking period has passed (the chunk is bumped again: the tile is free). Reads never rely on the
  sweeper for correctness: "is visible" is always evaluated as `now() < end AND moderation = 'visible'` —
  the sweeper only keeps chunk caches fresh.
- Renting an empty tile: coordinates are canonicalised, checked to be inside bounds, the price is held in the
  wallet, then the rental and its hold are written in a single transaction. Errors map to API answers:
  not enough coins (an `invalid` result on `days`) and `tile_taken`.

**As built (M4).** `tiles::rentals` (`create`, `renew`, `sweep`) over the pure rules in
`tiles_core::rentals`:

- Rows carry `status` `active → grace → expired` (plus `cancelled`); the sweeper moves `active` to `grace`
  when the paid period ends (republishing the listing so its chunk drops the tile and its objects are
  unpublished: the listing is **archived**, not moderated) and `grace` to `expired` when the blocking
  period ends. It is the handler of topic `tiles.rentals.sweep`, which the bus schedule `rentals-sweep` publishes
  every `sweeper.interval_secs` (60) while `serve` runs (`tiles::jobs`; runs, retries and failures in
  the admin's Bus screens), and runs by hand with `baldosa tiles admin sweep`.
- Rent and renew lock the member's `users` row first, so a member's rentals serialise and the
  active-rentals cap holds; then they check the tile and the caps and write the rental with its hold (or pass
  use). A concurrent rent of the same tile fails on the `EXCLUDE` and rolls back; its hold is released:
  exactly one winner, the loser is not charged.
- **Lock order** everywhere: the member's user row, then listings (id order), then rentals.
  `rental.attach_ad` and `rental.renew` look up the rental's listing without a lock, lock it, then lock the rental
  and re-check; the sweeper reads its candidates without locks and moves each ended rental in its own
  transaction (listing, then the rental with `SKIP LOCKED`, re-checked); `grace → expired` uses `SKIP LOCKED`
  too. Busy or changed rentals wait for the next pass. `rental.attach_ad` and `rental.renew` are retried up to
  `database.deadlock_retries` times if Postgres still picks them as a deadlock victim (40P01).
- **Renewal** extends from the paid end while active; in the grace window it extends **from now**, so the
  renter does not pay for days the tile was off the wall. The new end may lie at most
  `limits.rentals.max_paid_ahead_days` (default 60) after now, and so may the end of a new purchase; the
  screens only offer lengths that fit and that the coins reach; the actions take any whole number of days, at most
  `limits.rentals.max_days`. Only the renter may renew; an expired rental cannot be renewed. Renewing from
  the grace window puts the tile back on the wall, so it is refused (`rental_limit`) when the member already
  has `limits.rentals.active_per_user` paid rentals running.
- A new rental may show one of the renter's ads that is not on a tile at once (`listing_id`); otherwise the
  renter picks or makes one in the CMS's ad picker, which calls `rental.attach_ad` (ads are CMS documents,
  ADR-0029). A listing still attached to a rental in its grace window moves to the new
  tile.
- In the UI, too little coin is an `invalid` result on the `days` field (with the shortfall in the
  banner); a taken tile is `error` `tile_taken`. Retries with the same `Idempotency-Key` replay (action
  record, and the payment key `rent:{user}:{key}` / `renew:{user}:{key}` in `wallet_holds` or `pass_uses`).
- Admin cancellation with refund (`admin.rental.cancel`, a refund in the wallet) is not built yet.
- **Reminder** (messaging step 5, [Messaging §15d](../../messaging/docs/messaging.md#15d-step-5-as-built-2026-12-17)): the bus
  schedule `tiles.rentals-remind` (every `sweeper.interval_secs`, while the sweeper is on) marks the `active` rentals whose paid period ends within `limits.rentals.expiry_reminder_secs` (a day)
  as reminded of that end (`rentals.reminded_until`, migration 0027) and, in the same transaction, asks
  messaging for `tiles.comes-down` (or `tiles.comes-down-no-coins`, when they cannot pay for one more day) to the renter (`tiles.messaging.request` on the bus):
  the tile, the end, `pricing.grace_days`, a link to the tile on the wall (`[messaging] links_base_url` +
  `/@x,y`) and the ad's title. A renewal moves the end, so the renter is reminded again before the new
  one; a period no longer than the lead (a short pass) gets none; at most
  `limits.rentals.reminders_per_pass` per pass, the rest next pass. It locks only rentals, `SKIP LOCKED`.

### 6.1 Paying from the platform wallet

Baldosa cannot pay in the transaction that writes the rental, so a coin payment is a **hold** in the
wallet, captured after commit (ADR-0026 §3, [contract](../../store/docs/store-contract.md) "App → store"). Prices and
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
- **Locks:** the transaction locks the member's `users` row, so a member's rentals serialise (active cap).
- **Coins after a pass:** a key that already paid with a pass is refused (`idempotency_key_reused`) before
  any hold is placed.
- **Capture:** tried inline right after the commit; the `tiles.wallet.capture` message committed with the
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
- **Insufficient funds** (`402`) is a field error on `days`, with the wallet's balance; the wallet
  unreachable is `wallet_unavailable` (nothing charged, nothing written).
- **Taking a tile down** (`rental.take_down`, only its renter, also in the grace window): the rental becomes `cancelled`, the tile is
  free at once, the picture goes to *Saved pictures*, and no coins come back ([ADR-0065](../../docs/adr/0065-any-number-of-days-and-taking-a-tile-down.md)).
- **Coins screens** (`/coins`: balance, history, a code, asking for coins) are the store's, mounted in Baldosa
  ([Store §7](../../store/docs/store.md#7-the-wallet)). A hold's memo is what the history says: "Glaze workshop, 30 days".
- **Balances** on the wallet, rent and admin user screens come from `GET /internal/wallet/users/{id}`; the
  wallet screen links to `/store/wallet` for history and vouchers (web clients only).

### 6.2 The first tile

Someone who has never had a tile gets a path of its own on a free tile, in this order: a picture, sign in, then coins.

1. On the device ([ADR-0063](../../docs/adr/0063-the-first-tile-starts-on-the-device.md), `clients/web/src/shell/hang/`): "Find a free tile" or a tap on one, a picture, its
   frame, the picture in its place, a name, and signing in for those who have not. Nothing is sent before that. Then the picture is
   uploaded and saved as an ad, and `rental.choose_ad` leads to step 2.
2. `/rent/{x}/{y}/with/{ad}` (`ui/screens/first_tile.rs`): what it costs, as days of light, and one button.
3. The button is an ordinary `rental.create` with `listing_id`, so the hold, the capture, the caps and the ledger
   are those of every purchase. If the tile was taken meanwhile, it leads to the nearest free one instead (at most
   `limits.rentals.move_steps` away) and charges nothing.
4. `/up/{x}/{y}`: it is on the wall. The app turns the lights back up.

A client without step 1 starts at `/rent/{x}/{y}`, which opens the CMS's new-ad form with `then=rental.choose_ad`, or offers an ad made before.
Later tiles use step 1 as well (somebody with saved pictures chooses one of those or a new one, `/rent/{x}/{y}`), and then the ordinary screen of `/rent/{x}/{y}/with/{ad}` with a length to choose.

The length is `pricing.first_tile_days` (30, which `coins.welcome_bonus` pays for; 0 turns the path off), or what the coins
reach when that is less ("Not quite a month"); `rental.create` refuses a longer one. "First" is read from `rentals`, so nothing is stored for it. People
holding a tile pass, and every later tile, get the ordinary screen.

## 7. Admin powers

- Grant coins to any member, with mandatory memo (an app grant in the wallet).
- Vouchers, coin history and balances: in the store admin (Wallet section).
- See and resolve rentals whose coins could not be collected (`/admin/wallet`).
- Cancel a rental with or without refund.
- Take a picture off the wall, with a reason its owner reads, and put it back (bumps chunk version; the days wait meanwhile).
- All admin actions are written to `audit_log`.

## 8. Passes from the store

> Not offered since 2026-12-28, until after the demo: `store.offer_passes = false`, and the store's plans are hidden
> ([Store §3.2](../../store/docs/store.md#32-the-catalogue-as-code)). Passes people hold still show and work.

Since 2026-12-12 Baldosa is the first subscriber of the platform store ([Store](../../store/docs/store.md) §14, wire
contract in [../../store/docs/store-contract.md](../../store/docs/store-contract.md)). The store sells two grant types:

| Grant type | One pass… |
|---|---|
| `tiles.tile_pass {days}` | buys one free tile for **exactly** `days`, without coins |
| `tiles.renewal_pass {days}` | extends one of the holder's tiles by **exactly** `days`, without coins |

- `days` is 1..=`limits.store.pass_days_max` (60, at most `max_days` and `max_paid_ahead_days`). It need
  not be a length the screens offer: a pass is a product, not a price. A tile pass still obeys the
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
  rental bought with a tile pass has no hold and `price_paid = 0` (a deferred constraint trigger insists
  that a rental without a hold has a tile-pass use of its renter); renewals with a pass add no coins to
  `price_paid`.
  Coins are never touched.
- **Screens:** the rent screen offers "Use a tile pass (2 left)" (free tile) or "Use a renewal pass" (own
  tile) next to paying with coins, listing only the lengths the caps allow; the wallet shows "Your passes"
  (count per kind and length) and, for web clients on an `https` origin only, "Buy passes", which opens
  `{store.public_path}/plans/{store.plan_slug}?return=/tiles/wallet`. iOS gets no buy button (App Store
  rules on digital goods). Admins see a user's passes on `/admin/users/{id}`.
- **Store grants** (the bus subscription `tiles.grants` on `store.grant.*`; Baldosa answers on
  `tiles.grant.result`, [store contract](../../store/docs/store-contract.md#grants-on-the-bus)):
  - `store.grant.issued` → `applied` (again for any redelivery of the same `grant_id`), or `rejected` for an
    unknown type, invalid params or quantity, or a user suspended in Baldosa. A user Baldosa has never seen
    is created from the identity service's profile (`GET /internal/users/{id}`) exactly as their first
    sign-in would, welcome bonus included; unknown to identity or not active there → `rejected`; identity
    unreachable → the delivery retries. Refusals are kept in `pass_grant_rejections`.
  - `store.grant.revoke_requested` → takes back every unused pass of the lot: `revoked` when none was used,
    else `not_revocable` with `used`. Repeating it takes nothing more and answers the same. A revoke of a
    grant Baldosa refused → `not_revocable`, `used: 0`; of a grant it has never heard of → a retry (its issue
    may still be on the way).
  - Grant types that are not `tiles.*`, and any other topic → skipped.

## 9. Later: real money (options only)

Nothing here is planned for v1. Options and constraints are logged in
[ADR-0010](../../docs/adr/0010-future-monetisation-options.md): **coin packages** and/or **Telegram Stars**.

| Platform | Mechanism | Note |
|---|---|---|
| Web | Stripe Checkout → webhook → `purchase` transfer | Straightforward. |
| iOS | Apple In-App Purchase (consumable) → server verifies the transaction → `purchase` transfer | **Required by App Store rules** for digital goods sold inside the app; Stripe cannot be used for coins in the iOS app. Gifted/voucher coins are fine. |
| Telegram | Bot invoice in Stars (`XTR`) → `successful_payment` → `purchase` transfer or direct rental | Needs a Telegram bot and account linking |

## 10. Open questions

- Coin name and symbol (product Q1).
- Should members be able to gift coins to each other? Default: no (product Q6).
- Should listings expire silently, or should the owner get an email 3 days before? Default: email in v1.x.
