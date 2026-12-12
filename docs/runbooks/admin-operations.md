# Runbook · Admin operations

All of these are available on the **admin site** at `https://ehsandar.dev/admin/` (Baldosa's section;
[Admin site](../19-admin.md)), in Baldosa's own Admin screens (server-driven, so identical on web and iOS) and via the admin CLI (`baldosa admin …`, see [API §4](../06-api.md#4-admin-cli)). Every action is
recorded in the audit log.

> **Which ledger?** Check Admin → **Wallet** ("Coins are paid from"). Before the ledger migration
> (`store.wallet = "local"`) everything below works as written. After it (`store`), coins live in the
> platform wallet: grants still work from Baldosa (they become wallet grants), but **vouchers** are created,
> disabled and redeemed in the store (store admin; members use `/store/wallet`), and a member's coin history
> is in the store's admin.

## Gift coins to someone

1. Ask them to sign in once (so their account exists).
2. Admin → Users → search by email → **Grant coins**.
3. Enter amount (up to `limits.coins.admin_grant_max`) and a memo (e.g. "Welcome, Ana!"). The memo appears in
   their wallet history. Coins come from the mint and have no cash value.

From the CLI (a retried command with the same `--idempotency-key` is a no-op):

```bash
platform run baldosa-api admin grant --email ana@example.com --amount 200 --memo "Welcome, Ana!"
```

In `store` mode the same screen and command grant through the wallet (`POST /internal/wallet/grants`); if
the store is unreachable the grant fails with nothing granted: retry later with the same key.

## Create a voucher

In `store` mode: store admin → Vouchers (Baldosa's voucher actions answer "Vouchers live in the store's
wallet now"). Pre-migration vouchers were copied with their redemptions and keep working there.

1. Admin → Vouchers → **New voucher**.
2. Choose amount, maximum redemptions, optional last day (works until the end of that day, UTC) and a note
   only admins see. A code like `SOL-TEJA-4821` is generated (or type your own).
3. Share the code. Friends redeem it in **Wallet → Redeem a voucher** (case and spaces do not matter, one
   redemption per member, 20 attempts per hour). Redemptions are visible on the voucher page; disable it at
   any time (coins already redeemed stay).

From the CLI:

```bash
platform run baldosa-api admin voucher create --amount 100 --max 20 --expires 2027-01-31 --note family
platform run baldosa-api admin voucher list
platform run baldosa-api admin voucher disable SOL-TEJA-4821
```

There is no automatic welcome bonus (`coins.welcome_bonus = 0`): hand out a voucher instead.

Tip: one voucher per group ("family", "work") makes it easy to see who joined from where.

## Grow the world

1. Look at the wall zoomed out and decide which edge(s) need room.
2. Admin → World → **Grow**: enter tile counts for north / south / east / west.
3. Preview shows the new bounds and size; confirm.
4. The publisher republishes `world.json`; open clients pick up the new bounds within ~10 s and re-centre seamlessly.

Notes: growth cannot be undone (the world never shrinks). Grow in modest steps — a fuller wall feels better than an empty one.

From the CLI (the in-app screen previews the new bounds before you confirm):

```bash
platform run baldosa-api admin world            # show bounds and version
platform run baldosa-api admin world grow --east 8 --south 4
```

Each edge grows by at most `limits.world.grow_per_edge_max` tiles, up to `limits.world.max_width/height`.
The change is recorded in `world_changes` and the running publisher republishes `world.json`.

## Hide a listing (moderation)

1. Open the tile → **Admin: hide**, or Admin → Reports → open report → **Hide listing**.
2. The listing's bucket objects are deleted and purged from Cloudflare's cache, and the chunk is republished. The tile shows as empty to everyone except the owner, who sees "Hidden by moderator".
3. Hiding resolves the listing's open reports; **Unhide listing** on the report (or
   `baldosa admin listing unhide <id>`) brings it back under a new revision. Reports that need no action:
   **Resolve without action**.
4. Cancelling a rental with refund is not built yet.

From the CLI:

```bash
platform run baldosa-api admin listing hide <listing_id>
platform run baldosa-api admin listing unhide <listing_id>
```

## Rentals that ended

The sweeper (a bus schedule inside `serve`, `rentals-sweep`) moves rentals whose paid period ended into
their grace window (the tile leaves the wall at once in any case) and expires them after
`pricing.grace_days`. Its runs, retries and failures are in the admin site under Baldosa → Bus, where a
failed run can be retried and the schedule paused or run now. To run one pass by hand:

```bash
platform run baldosa-api admin sweep
```

## Rentals whose coins could not be collected (wallet attention)

Only in `store` mode. A rental pays with a hold in the wallet, captured by the bus right after the rental is
written. If the capture fails for good (the store released the hold first, for example after an outage
longer than its 10-minute hold expiry), the tile stays rented but the coins were not collected. You see it:

- Admin → **Wallet** → *Needs attention*: rental or renewal, coins, reason, user and rental ids;
- Admin → Bus → deliveries, status *dead*, subscription `wallet-capture`;
- the audit log (`wallet.capture_failed`) and the server log (`WALLET ATTENTION`).

Holds whose capture died without a trace (a lost lease, a handler timeout) are found by the
`wallet-reconcile` schedule once they are older than the hold TTL, and show up here the same way.

Decide what to do (ask the member to pay again, cancel the rental, or let it go), then **Resolve** the row.
If the reason is *Every capture attempt failed* (the store was unreachable) and the hold may still be alive,
**Retry** the dead delivery in Bus first: a successful capture settles it, then resolve.

## Suspend a user

Admin → Users → open the user → **Suspend**. Their sessions are revoked, their tiles leave the wall, and they
cannot sign in. **Reactivate** restores sign-in and puts their tiles back (moderation-hidden listings stay
hidden). You cannot suspend yourself. CLI:

```bash
platform run baldosa-api admin user suspend ana@example.com
platform run baldosa-api admin user reactivate ana@example.com   # alias: reinstate
platform run baldosa-api admin user show ana@example.com
```

A running server may serve a suspended user's cached session for up to `auth.session_cache_secs` after a CLI
suspension (the in-app action evicts it at once). Roles are not changed here: admins are the emails in
`auth.admin_emails`.

## Check the ledger

In `store` mode Baldosa's ledger is frozen history (it still checks); the live ledger check is the store's
(`GET /internal/wallet/check`, the store admin).

Admin → Audit log lists every grant, voucher change and suspension (the CLI shows as "CLI"). To verify the
books (all postings sum to zero, every balance equals its postings, no negative wallet, voucher counts match):

```bash
platform run baldosa-api admin check-ledger
```

It exits 1 and prints each violation if anything is off. The database refuses unbalanced transfers and direct
balance edits, so a violation means someone changed rows by hand with triggers disabled: restore from backup
or post a correcting transfer, never edit `accounts.balance`.

## Emergency: take the site read-only

Set `READ_ONLY=true` in `/etc/baldosa/env` and run:

```bash
systemctl restart baldosa-api
```

All mutations return `503 read_only`; browsing keeps working.

## The bucket looks wrong or stale

Check the publisher queue, then restore or rebuild if needed (both are safe to run at any time; they only
write objects derived from the database and never rewrite an existing immutable key):

```bash
platform run baldosa-api admin publish --status
```

Objects missing from the bucket (deleted by accident): write back only what is missing.

```bash
platform run baldosa-api admin publish --restore-missing
```

Everything must be regenerated (document schema change, new BUI major version, database restore):
every chunk and tile detail is republished under a new version.

```bash
platform run baldosa-api admin publish --all
```
