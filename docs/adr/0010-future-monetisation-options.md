# ADR-0010 · Future monetisation options (log, not a decision)

- **Status:** Deferred — options recorded, nothing to build now
- **Date:** 2026-11-29

## Context

v1 uses closed-loop coins issued only by the admin and vouchers ([ADR-0004](0004-closed-loop-coins.md)).
Eventually members may pay for tiles. This record keeps the options and their constraints in one place so
v1 does not paint us into a corner.

## Options on the table

### Option A · Coin packages

Members buy coin bundles (e.g. 100 / 500 / 1 200 coins). Purchase = a `purchase` ledger transfer from the
mint, recorded with the payment provider's reference as idempotency key.

| Channel | Mechanism | Notes |
|---|---|---|
| Web | Stripe Checkout + webhook | Fees ≈ 1.5–3 % + fixed; tax/VAT handled via Stripe Tax or manually |
| iOS | Apple In-App Purchase (consumables) + App Store Server API verification | Required by App Store rules for digital goods bought in the app; 15 % (Small Business Program) – 30 % commission |
| Android | Google Play Billing | Same logic as iOS |

### Option B · Telegram Stars for tiles

Telegram Stars (currency code `XTR`) is Telegram's in-app currency for digital goods. A Baldosa Telegram
bot (or Mini App) issues invoices via the Bot API (`sendInvoice` / `createInvoiceLink`, empty provider token),
answers `pre_checkout_query`, and on `successful_payment` credits coins or directly creates the rental.

| Pros | Cons |
|---|---|
| No card handling, no Stripe account; users buy Stars through Telegram (Apple/Google IAP or @PremiumBot) | Requires users to have Telegram; adds a bot to operate |
| Fits a friends-and-family audience that already uses Telegram | Linking the Telegram user to the Baldosa account needs a linking flow |
| Stars can be converted by the developer via Telegram's withdrawal programme | Subject to Telegram's terms and rates; in the iOS app we still must not steer users to external purchase |

### Option C · Keep it free

Coins stay a gift-only currency forever. Zero compliance work.

## Constraints already honoured by v1 (so any option can be added later)

1. All coin movements are ledger transfers with idempotency keys → a `purchase` kind plugs in without schema changes.
2. Coin amounts are integers with no fiat value attached → packages are just a price table.
3. Rentals are paid in coins only → whatever the funding source, the rental flow stays the same.
4. Payment UI would be a **native island** (`purchase`) in BUI ([ADR-0008](0008-own-sdui-protocol.md)), since every
   channel requires platform SDKs.

## Things to check before choosing

- Legal and tax position for selling digital goods from the author's country of residence.
- App Store guidelines current at the time (anti-steering rules differ by region).
- Whether coins must expire or be refundable under consumer law once they are bought with money.
