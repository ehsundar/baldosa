# 20a · Store ↔ app contract (internal HTTP)

The exact wire contract between the store (`store/`, [20-store.md](20-store.md)) and a subscribing app
(Baldosa first). Both sides implement and test against this page; change it only together.

## Ports and config

| Process | Listener | Purpose |
|---|---|---|
| store | `127.0.0.1:8085` | public API, behind the gateway at `/store/api/*` |
| store | `127.0.0.1:8086` | internal API (`/internal/...`), never routed by Caddy |
| baldosa | `127.0.0.1:8090` | Baldosa's internal listener; the store calls `http://127.0.0.1:8090/internal/store/...` |

Store config: `[subscribers.<id>] internal_url = "http://127.0.0.1:8090/internal/store"`, `secret = "…"`
(env `STORE_SUBSCRIBERS__BALDOSA__SECRET`). App config (Baldosa): `[store] internal_url =
"http://127.0.0.1:8086"`, `secret = "…"` (env `BALDOSA_STORE__SECRET`), `public_path = "/store"`,
`subscriber_id = "baldosa"`. Local dev secret on both sides: `dev-baldosa-store-secret`.

## Signing (both directions)

Every internal request carries:

- `Store-Subscriber: <id>` (e.g. `baldosa`) — on app → store calls, so the store knows which secret to use.
- `Store-Signature: t=<unix seconds>,v1=<lowercase hex HMAC-SHA256(secret, "<t>.<METHOD>.<path>.<raw body>")>`,
  where `METHOD` is upper case (`GET`, `POST`) and `path` is the request target as sent, path plus `?query` if
  any, starting with `/` and including the listener's prefix (e.g. `/internal/store/events`,
  `/internal/wallet/holds/0193…/capture`); the body of a `GET` is the empty string. Binding method and path
  means a signed request cannot be replayed against another endpoint. Receivers reject a missing/invalid signature with `401` and a `t` more than
  `300` seconds from now (config `limits`) with `401`. Compare in constant time.
- `Idempotency-Key: <string>` on state-changing calls.

## Store → app

All under `{internal_url}`; JSON bodies; `Content-Type: application/json`.

### `GET /grant-types` → 200

```json
[{ "type": "baldosa.tile_pass", "name": "Tile pass", "unit": "pass", "revocable": true,
   "params_schema": { "type": "object", "required": ["days"], "additionalProperties": false,
     "properties": { "days": { "type": "integer", "minimum": 1, "maximum": 60 } } } }]
```

Each `type` must start with `<subscriber id>.`; the store ignores (and logs) others.

### `POST /grants/describe` → 200

Request: `{ "grants": [ { "type": "baldosa.tile_pass", "quantity": 3, "params": { "days": 30 } } ] }`
Response, same length and order: `[ { "title": "3 tile passes", "lines": ["Rent any free tile for 30 days"], "icon": "grid" } ]`
A grant the app cannot accept → `422 { "errors": [ { "index": 0, "message": "…" } ] }`.

### `POST /events` → 200 / 409 / 5xx

Request (`Idempotency-Key` = the bus message id):

```json
{ "message_id": "uuid", "topic": "grant.issued",
  "payload": { "grant_id": "uuid", "order_id": "uuid", "user_id": "uuid", "grant_type": "baldosa.tile_pass",
               "quantity": 3, "params": { "days": 30 } } }
```

```json
{ "message_id": "uuid", "topic": "grant.revoke_requested",
  "payload": { "grant_id": "uuid", "order_id": "uuid", "user_id": "uuid", "grant_type": "baldosa.tile_pass",
               "quantity": 3, "reason": "refund" } }
```

`user_id` is the platform user id (identity's `sub`, the id in `X-Auth-User-Id`).

Answers (200):

| Body | Meaning |
|---|---|
| `{"status":"applied","summary":"3 tile passes added"}` | applied now or earlier (idempotent by `grant_id`) |
| `{"status":"rejected","reason":"…"}` | permanent; never retried |
| `{"status":"revoked","summary":"…"}` | revoke done in full |
| `{"status":"not_revocable","used":2,"summary":"…"}` | revoke partly or not at all possible; `used` = units already used |
| `{"status":"skipped"}` | topic the app does not handle |

`409`, `5xx`, timeout or network error → the store retries with back-off. Apps must apply each `grant_id`
at most once and treat a revoke of an unknown `grant_id` as `not_revocable` with `used: 0` only after
checking it was never applied (if the issue has not arrived yet, answer `409` so it is retried).

## App → store (wallet)

Base `[store] internal_url`, signed as above with `Store-Subscriber`.

```
POST /internal/wallet/holds              {user_id, amount, idempotency_key, memo}
     → 200 {hold_id, expires_at, balance_after}    | 402 {error:"insufficient_funds", balance}
POST /internal/wallet/holds/{id}/capture  {}       → 200 {status:"captured"}  (idempotent) | 409 {error:"hold_released"}
POST /internal/wallet/holds/{id}/release  {}       → 200 {status:"released"}  (idempotent) | 409 {error:"hold_captured"}
GET  /internal/wallet/users/{user_id}              → 200 {balance}   (0 for an unknown user)
POST /internal/wallet/grants              {user_id, amount, kind, idempotency_key, memo}
     → 200 {transfer_id, balance_after}    kind ∈ welcome | grant | voucher (mint → member; app-initiated credits)
```

Amounts are integer coins. `user_id` is the platform user id.

### Ledger migration (one-off, ADR-0026 §4)

```
POST /internal/wallet/import   (signed, Store-Subscriber: baldosa)
{ "source": "baldosa",
  "transfers": [ { "source_id": "<baldosa transfer id>", "kind": "<original kind>", "created_at": "RFC 3339",
                   "user_id": "<platform user id>", "amount": 120, "direction": "credit" | "debit",
                   "memo": "…" } ] }
→ 200 { "imported": 10, "already": 2, "balances": { "<user_id>": 340 } }
```

- Each item becomes one wallet transfer of kind `migration` (mint → member for `credit`, member → revenue
  for `debit`) with idempotency key `migration:<source>:<source_id>`, keeping the original kind, time and id
  in its metadata; a repeated item counts as `already`. Batches of at most `limits.wallet.import_batch_max`.
  Items are applied in the order given; a debit that would make a balance negative fails the whole batch
  with `422 { "error": "negative_balance", "source_id": … }`.
- Vouchers: `POST /internal/wallet/import-vouchers { "source": "baldosa", "vouchers": [ { "source_id",
  "code_hash", "amount", "max_redemptions", "expires_at", "disabled", "redemptions": [ { "user_id",
  "redeemed_at" } ] } ] }` → `200 { "imported", "already" }`; `code_hash` = lowercase hex SHA-256 of
  the code after Baldosa's former voucher normalisation (trim, upper case, runs of space/`_`/`-` → one `-`),
  which the store keeps as `wallet::vouchers::normalise_code`; the store redeems by hash, so migrated codes keep working. Imported vouchers
  have no plaintext code; imported redemptions carry no transfer (their coins come through `/import`).
- `GET /internal/wallet/check` → `200 { "ok": true, "issued", "held", "spent", "members_total" }` (the ledger check).
- Other answers: `400 {error:"invalid", message}` (a malformed item, a batch over the cap, or `source` not the
  calling app), `409 {error:"idempotency_conflict", source_id}` (a transfer imported before with different
  values), `409 {error:"code_taken", source_id}` (another voucher has that code hash). A refused batch writes
  nothing. Store caps on new grants and vouchers do not apply to imported history; the ledger's rules do.
