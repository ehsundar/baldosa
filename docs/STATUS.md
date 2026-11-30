# Build status

Work in progress — the autonomous build of M0–M4 (server + web) is under way. This file is rewritten at the end.

| Milestone | State |
|---|---|
| M0 Foundations | Done (2026-11-30). Git remote / branch protection need a human. |
| M1 Read-only wall | Done locally (2026-11-30): seeded 64×64 world renders from MinIO at 3.5–3.8 ms mean / 6.4–7.6 ms p95 per frame (2880×1800, DPR 2). Real deploy prepared, not executed. |
| M2 BUI + sign-in | Done (2026-11-30): BUI 1.0 (29 components, 70 fixtures passing on web), dev + Google sign-in with server nonces, sessions, `/me`, published tile sheets. Real Google client id needs a human. |
| M3 Coins | Done (2026-11-30): double-entry ledger with DB-enforced invariants (ADR-0013), vouchers, audit, idempotent actions, wallet + admin screens, `check-ledger`. Seven non-blocking review findings scheduled with the M4 fix round. |
| M4 Rentals & listings | In progress |
