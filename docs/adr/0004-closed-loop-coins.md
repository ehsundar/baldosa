# ADR-0004 · Closed-loop internal coins instead of real payments

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

Renting tiles needs a price, but the author does not want to deal with payment providers, taxes or refunds
in a hobby project, and wants to gift value to friends and family for testing.

## Decision

Introduce an internal coin with these properties:

- Issued only by the system *mint* (admin grants, vouchers, welcome bonus).
- Spent only on rentals (to a *revenue* account).
- **No cash-out, no exchange, no member-to-member transfers** in v1.
- Recorded in a double-entry ledger with integer amounts and idempotent transfers.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Free rentals with quotas | Simplest | No sense of value; hard to evolve into payments |
| Stripe from day one | Real revenue | Tax, compliance, refunds, and on iOS Apple requires In-App Purchase for digital goods anyway |
| Plain `balance` column, no ledger | Less code | No audit trail; impossible to reconcile when purchases arrive |

## Consequences

- Adding purchases later is a new transfer kind (`purchase`) and an integration, not a redesign.
- On iOS, coin **purchases** must go through Apple In-App Purchase; vouchers and grants are unaffected.
- The UI and terms must state clearly that coins have no monetary value.
