//! The internal API apps call (store/docs/store-contract.md "App → store"), on its own listener. Every
//! request names the app in `Store-Subscriber` and is signed with that app's secret (`crate::signing`);
//! a missing or wrong signature, or a stale one, is `401`.
//!
//! ```text
//! POST /internal/wallet/holds              {user_id, amount, idempotency_key, memo}
//!      → 200 {hold_id, expires_at, balance_after} | 402 {error:"insufficient_funds", balance}
//! POST /internal/wallet/holds/{id}/capture → 200 {status:"captured"} | 409 {error:"hold_released"}
//! POST /internal/wallet/holds/{id}/release → 200 {status:"released"} | 409 {error:"hold_captured"}
//! GET  /internal/wallet/users/{user_id}    → 200 {balance}
//! POST /internal/wallet/grants             {user_id, amount, kind, idempotency_key, memo}
//!      → 200 {transfer_id, balance_after}
//! GET  /internal/events?subscriber=&after= → 200 {events: [{message_id, topic, payload}], next}
//! POST /internal/wallet/import             {source, transfers: [...]}  (one-off ledger migration)
//!      → 200 {imported, already, balances} | 422 {error:"negative_balance", source_id}
//! POST /internal/wallet/import-vouchers    {source, vouchers: [...]}   → 200 {imported, already}
//! GET  /internal/wallet/check              → 200 {ok, issued, held, spent, members_total}
//! ```
//!
//! Other answers: `400 {error:"invalid", message}`, `404 {error:"not_found"}`,
//! `409 {error:"idempotency_conflict"}`, `422 {error:"rejected", message}` (a ledger rule, e.g. the
//! balance ceiling).

use std::collections::BTreeMap;

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::Request,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::AppState,
    audit, signing,
    wallet::{
        self, WalletError, check,
        holds::{self, HoldError, HoldRequest, Settle},
        import::{self, ImportError, ImportTransfer, ImportVoucher},
        ledger::{self, LedgerError, TransferKind},
    },
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/internal/wallet/holds", post(place_hold))
        .route("/internal/wallet/holds/{id}/capture", post(capture))
        .route("/internal/wallet/holds/{id}/release", post(release))
        .route("/internal/wallet/users/{user_id}", get(balance))
        .route("/internal/wallet/grants", post(grant))
        .route("/internal/events", get(events))
        .route("/internal/wallet/import", post(import_transfers))
        .route("/internal/wallet/import-vouchers", post(import_vouchers))
        .route("/internal/wallet/check", get(ledger_check))
}

fn answer(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

fn error(status: StatusCode, code: &str) -> Response {
    answer(status, json!({ "error": code }))
}

fn invalid(message: impl Into<String>) -> Response {
    answer(
        StatusCode::BAD_REQUEST,
        json!({ "error": "invalid", "message": message.into() }),
    )
}

fn internal_error(e: impl std::fmt::Display) -> Response {
    tracing::error!(error = %e, "internal API error");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal")
}

/// Set by [`verify_signature`] on a request whose signature it checked: the calling app. Any copy a
/// client sends is removed first.
const VERIFIED_HEADER: &str = "x-store-verified-subscriber";

/// Checks every internal request's `Store-Signature` over `<t>.<METHOD>.<path?query>.<raw body>` with the
/// secret of the app named in `Store-Subscriber`; `401` otherwise.
pub async fn verify_signature(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let (mut parts, body) = req.into_parts();
    parts.headers.remove(VERIFIED_HEADER);
    let unauthorised = || error(StatusCode::UNAUTHORIZED, "unauthorized");
    let Ok(bytes) = axum::body::to_bytes(body, state.config.limits.api.internal_body_bytes).await
    else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "too_large");
    };
    let get = |name: &str| parts.headers.get(name).and_then(|v| v.to_str().ok());
    let Some(id) = get(signing::SUBSCRIBER_HEADER).map(str::to_owned) else {
        return unauthorised();
    };
    let Some(sub) = state.config.subscribers.get(&id) else {
        return unauthorised();
    };
    if let Some(why) = state.config.subscriber_problem(&id) {
        // An empty or weak secret would let anyone sign as this app.
        tracing::warn!(subscriber = %id, problem = why, "refused a call from a misconfigured app");
        return unauthorised();
    }
    let target = parts
        .uri
        .path_and_query()
        .map_or_else(|| parts.uri.path().to_owned(), |pq| pq.as_str().to_owned());
    if let Err(e) = signing::verify_request(
        &sub.secret,
        get(signing::SIGNATURE_HEADER),
        parts.method.as_str(),
        &target,
        &bytes,
        OffsetDateTime::now_utc().unix_timestamp(),
        state.config.limits.events.signature_tolerance_secs,
    ) {
        tracing::warn!(subscriber = %id, error = %e, "refused an internal request");
        return unauthorised();
    }
    if let Ok(v) = HeaderValue::from_str(&id) {
        parts.headers.insert(VERIFIED_HEADER, v);
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}

/// The calling app, as [`verify_signature`] checked it.
fn authenticate(_: &AppState, headers: &HeaderMap, _body: &[u8]) -> Result<String, Response> {
    headers
        .get(VERIFIED_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unauthorized"))
}

fn parse<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|e| invalid(format!("the body does not fit: {e}")))
}

fn hold_error(e: HoldError) -> Response {
    match e {
        HoldError::InsufficientFunds { balance } => answer(
            StatusCode::PAYMENT_REQUIRED,
            json!({ "error": "insufficient_funds", "balance": balance }),
        ),
        HoldError::Invalid(m) => invalid(m),
        HoldError::KeyConflict => error(StatusCode::CONFLICT, "idempotency_conflict"),
        HoldError::NotFound => error(StatusCode::NOT_FOUND, "not_found"),
        HoldError::Released => error(StatusCode::CONFLICT, "hold_released"),
        HoldError::Captured => error(StatusCode::CONFLICT, "hold_captured"),
        HoldError::Wallet(WalletError::Ledger(r)) => answer(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": "rejected", "message": r.to_string() }),
        ),
        other => internal_error(other),
    }
}

#[derive(Deserialize)]
struct HoldBody {
    user_id: Uuid,
    amount: i64,
    idempotency_key: String,
    #[serde(default)]
    memo: Option<String>,
}

async fn place_hold(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let app = match authenticate(&state, &headers, &body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let b: HoldBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let req = HoldRequest {
        subscriber: &app,
        user_id: b.user_id,
        amount: b.amount,
        idempotency_key: &b.idempotency_key,
        memo: b.memo.as_deref(),
    };
    match holds::place(
        &state.db,
        &state.publisher,
        &state.config.limits.wallet,
        &req,
    )
    .await
    {
        Ok(p) => answer(
            StatusCode::OK,
            json!({
                "hold_id": p.hold_id,
                "expires_at": p.expires_at.format(&Rfc3339).unwrap_or_default(),
                "balance_after": p.balance_after,
            }),
        ),
        Err(e) => hold_error(e),
    }
}

async fn settle(
    state: AppState,
    headers: HeaderMap,
    body: Bytes,
    id: &str,
    how: Settle,
) -> Response {
    let app = match authenticate(&state, &headers, &body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Ok(id) = id.parse::<Uuid>() else {
        return error(StatusCode::NOT_FOUND, "not_found");
    };
    match holds::settle_now(
        &state.db,
        &app,
        id,
        how,
        state.config.limits.wallet.balance_max,
    )
    .await
    {
        Ok(()) => answer(
            StatusCode::OK,
            json!({ "status": if how == Settle::Capture { "captured" } else { "released" } }),
        ),
        Err(e) => hold_error(e),
    }
}

async fn capture(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    settle(state, headers, body, &id, Settle::Capture).await
}

async fn release(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    settle(state, headers, body, &id, Settle::Release).await
}

async fn balance(
    State(state): State<AppState>,
    Path(user): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = authenticate(&state, &headers, b"") {
        return r;
    }
    let Ok(user) = user.parse::<Uuid>() else {
        return error(StatusCode::NOT_FOUND, "not_found");
    };
    match ledger::balance_of(&state.db, user).await {
        Ok(b) => answer(StatusCode::OK, json!({ "balance": b })),
        Err(e) => internal_error(e),
    }
}

#[derive(Deserialize)]
struct GrantBody {
    user_id: Uuid,
    amount: i64,
    kind: String,
    idempotency_key: String,
    #[serde(default)]
    memo: Option<String>,
}

async fn grant(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let app = match authenticate(&state, &headers, &body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let b: GrantBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let limits = &state.config.limits.wallet;
    let kind = match b.kind.as_str() {
        "welcome" => TransferKind::Welcome,
        "grant" => TransferKind::Grant,
        "voucher" => TransferKind::Voucher,
        _ => return invalid("kind must be welcome, grant or voucher"),
    };
    if b.idempotency_key.is_empty()
        || b.idempotency_key.chars().count() > limits.idempotency_key_chars
    {
        return invalid(format!(
            "idempotency_key must be 1 to {} characters",
            limits.idempotency_key_chars
        ));
    }
    if let Err(e) = ledger::check_amount(b.amount, limits.app_grant_max) {
        return invalid(e.to_string());
    }
    let memo = match wallet::check_memo(b.memo.as_deref().unwrap_or(""), limits.memo_chars, false) {
        Ok(m) => m,
        Err(e) => return invalid(e.to_string()),
    };
    let result = async {
        let mut tx = state.db.begin().await?;
        let c = wallet::credit(
            &mut tx,
            kind,
            b.user_id,
            b.amount,
            format!("app:{app}:{}", b.idempotency_key),
            memo.as_deref(),
            None,
            limits.balance_max,
        )
        .await?;
        if !c.replayed {
            audit::record(
                &mut tx,
                None,
                "wallet.app_grant",
                json!({ "subscriber": app, "user_id": b.user_id, "kind": b.kind, "amount": b.amount,
                        "transfer_id": c.transfer_id }),
            )
            .await?;
        }
        tx.commit().await?;
        Ok::<_, WalletError>(c)
    }
    .await;
    match result {
        Ok(c) => answer(
            StatusCode::OK,
            json!({ "transfer_id": c.transfer_id, "balance_after": c.balance_after }),
        ),
        Err(WalletError::IdempotencyConflict) => {
            error(StatusCode::CONFLICT, "idempotency_conflict")
        }
        Err(WalletError::Ledger(r @ (LedgerError::BalanceCap { .. } | LedgerError::Overflow))) => {
            answer(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "error": "rejected", "message": r.to_string() }),
            )
        }
        Err(e) => internal_error(e),
    }
}

async fn events(
    State(state): State<AppState>,
    Query(q): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let app = match authenticate(&state, &headers, b"") {
        Ok(a) => a,
        Err(r) => return r,
    };
    if q.get("subscriber").map(String::as_str) != Some(app.as_str()) {
        return invalid("subscriber must be the calling app");
    }
    let after = match q.get("after").filter(|a| !a.is_empty()) {
        None => None,
        Some(a) => match a.parse::<Uuid>() {
            Ok(u) => Some(u),
            Err(_) => return invalid("after must be a message id"),
        },
    };
    let rows = sqlx::query!(
        "SELECT message_id, topic, payload FROM grant_events
          WHERE subscriber = $1 AND ($2::uuid IS NULL OR message_id > $2)
            AND created_at < now() - make_interval(secs => $4::bigint)
          ORDER BY message_id LIMIT $3",
        app,
        after,
        state.config.limits.events.pull_page_size,
        state.config.limits.events.pull_lag_secs
    )
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => {
            let next = rows.last().map(|r| r.message_id).or(after);
            let events: Vec<Value> = rows
                .into_iter()
                .map(|r| json!({ "message_id": r.message_id, "topic": r.topic, "payload": r.payload }))
                .collect();
            answer(StatusCode::OK, json!({ "events": events, "next": next }))
        }
        Err(e) => internal_error(e),
    }
}

fn import_error(e: ImportError) -> Response {
    match e {
        ImportError::Invalid(m) => invalid(m),
        ImportError::NegativeBalance { source_id } => answer(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": "negative_balance", "source_id": source_id }),
        ),
        ImportError::Conflict { source_id } => answer(
            StatusCode::CONFLICT,
            json!({ "error": "idempotency_conflict", "source_id": source_id }),
        ),
        ImportError::CodeTaken { source_id } => answer(
            StatusCode::CONFLICT,
            json!({ "error": "code_taken", "source_id": source_id }),
        ),
        ImportError::Rule(r) | ImportError::Wallet(WalletError::Ledger(r)) => answer(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": "rejected", "message": r.to_string() }),
        ),
        other => internal_error(other),
    }
}

#[derive(Deserialize)]
struct ImportBody {
    source: String,
    transfers: Vec<ImportTransfer>,
}

/// Only the calling app may import its own history.
fn own_source(app: &str, source: &str) -> Result<(), Response> {
    if app == source {
        Ok(())
    } else {
        Err(invalid("source must be the calling app"))
    }
}

async fn import_transfers(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let app = match authenticate(&state, &headers, &body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let b: ImportBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    if let Err(r) = own_source(&app, &b.source) {
        return r;
    }
    match import::import(
        &state.db,
        &b.source,
        &b.transfers,
        &state.config.limits.wallet,
    )
    .await
    {
        Ok(i) => {
            let balances: BTreeMap<String, i64> = i
                .balances
                .into_iter()
                .map(|(u, b)| (u.to_string(), b))
                .collect();
            if i.imported > 0 {
                tracing::info!(source = %b.source, imported = i.imported, already = i.already, "ledger import");
            }
            answer(
                StatusCode::OK,
                json!({ "imported": i.imported, "already": i.already, "balances": balances }),
            )
        }
        Err(e) => import_error(e),
    }
}

#[derive(Deserialize)]
struct ImportVouchersBody {
    source: String,
    vouchers: Vec<ImportVoucher>,
}

async fn import_vouchers(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let app = match authenticate(&state, &headers, &body) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let b: ImportVouchersBody = match parse(&body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    if let Err(r) = own_source(&app, &b.source) {
        return r;
    }
    match import::import_vouchers(
        &state.db,
        &b.source,
        &b.vouchers,
        &state.config.limits.wallet,
    )
    .await
    {
        Ok((imported, already)) => answer(
            StatusCode::OK,
            json!({ "imported": imported, "already": already }),
        ),
        Err(e) => import_error(e),
    }
}

async fn ledger_check(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = authenticate(&state, &headers, b"") {
        return r;
    }
    let result = async {
        let report = check::run(&state.db).await?;
        let totals = wallet::totals(&state.db).await?;
        Ok::<_, sqlx::Error>((report, totals))
    }
    .await;
    match result {
        Ok((report, t)) => answer(
            StatusCode::OK,
            json!({
                "ok": report.ok(),
                "issued": t.issued,
                "held": t.held,
                "spent": t.spent,
                "members_total": t.in_wallets,
            }),
        ),
        Err(e) => internal_error(e),
    }
}
