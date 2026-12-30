//! "Ask for coins" (ADR-0066, store/docs/store.md §7): a member says what they would put up; whoever holds the
//! role `[coins] alert_role` gets a message, reads it in the admin, and gives coins or not. The answer goes
//! back to the member as a message. One request is open per person at a time.

use serde_json::json;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{WalletError, check_memo, credit, ledger, ledger::TransferKind};
use crate::{audit, config::Config};

/// Published for every new request: `{request_id, app}`.
pub const ASKED: &str = "store.coins.asked";
/// Published for every answer: `{request_id, given}` (0 for none).
pub const ANSWERED: &str = "store.coins.answered";
/// To whoever answers.
pub const ASKED_TEMPLATE: &str = "store.coins-asked";
/// To the member.
pub const GIVEN_TEMPLATE: &str = "store.coins-given";
pub const DECLINED_TEMPLATE: &str = "store.coins-declined";
/// What the member's history calls coins given for a request.
pub const MEMO: &str = "You asked for coins";

#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    #[error("say what it is for, up to {max} characters")]
    Reason { max: usize },
    #[error("a request is open already")]
    AlreadyOpen,
    #[error("too many requests lately")]
    TooMany,
    #[error("there is no such request")]
    NotFound,
    #[error("the request has been answered")]
    Answered,
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error(transparent)]
    Bus(#[from] bus::Error),
}

impl From<sqlx::Error> for RequestError {
    fn from(e: sqlx::Error) -> Self {
        Self::Wallet(e.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoinRequest {
    pub id: Uuid,
    pub user_id: Uuid,
    pub app: String,
    pub reason: String,
    pub status: String,
    pub amount: Option<i64>,
    pub answer: Option<String>,
    pub answered_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    /// From the people cache.
    pub name: Option<String>,
    pub email: Option<String>,
}

/// The member's open request, if any.
pub async fn open_of(
    db: impl PgExecutor<'_>,
    user: Uuid,
) -> Result<Option<CoinRequest>, sqlx::Error> {
    sqlx::query_as!(
        CoinRequest,
        r#"SELECT r.id, r.user_id, r.app, r.reason, r.status, r.amount, r.answer, r.answered_at,
                  r.created_at, p.name AS "name?", p.email AS "email?"
             FROM coin_requests r LEFT JOIN people p ON p.id = r.user_id
            WHERE r.user_id = $1 AND r.status = 'open'"#,
        user
    )
    .fetch_optional(db)
    .await
}

pub async fn get(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<CoinRequest>, sqlx::Error> {
    sqlx::query_as!(
        CoinRequest,
        r#"SELECT r.id, r.user_id, r.app, r.reason, r.status, r.amount, r.answer, r.answered_at,
                  r.created_at, p.name AS "name?", p.email AS "email?"
             FROM coin_requests r LEFT JOIN people p ON p.id = r.user_id
            WHERE r.id = $1"#,
        id
    )
    .fetch_optional(db)
    .await
}

/// Open requests, the oldest first, then answered ones, the newest first.
pub async fn list(db: impl PgExecutor<'_>, limit: i64) -> Result<Vec<CoinRequest>, sqlx::Error> {
    sqlx::query_as!(
        CoinRequest,
        r#"SELECT r.id, r.user_id, r.app, r.reason, r.status, r.amount, r.answer, r.answered_at,
                  r.created_at, p.name AS "name?", p.email AS "email?"
             FROM coin_requests r LEFT JOIN people p ON p.id = r.user_id
            ORDER BY (r.status = 'open') DESC,
                     CASE WHEN r.status = 'open' THEN r.created_at END ASC,
                     r.created_at DESC
            LIMIT $1"#,
        limit
    )
    .fetch_all(db)
    .await
}

/// Records what `user` asks for in `app`, and tells whoever answers. `Err(AlreadyOpen)` while one waits.
pub async fn ask(
    pool: &PgPool,
    publisher: &bus::Publisher,
    config: &Config,
    app: &str,
    user: Uuid,
    reason: &str,
) -> Result<Uuid, RequestError> {
    let limits = &config.limits.wallet;
    let max = limits.request_chars;
    let reason = reason.trim();
    // Lines are fine here, other control characters are not.
    let odd = |c: char| c.is_control() && c != '\n';
    let reason: String = reason.replace("\r\n", "\n");
    if reason.is_empty() || reason.chars().count() > max || reason.chars().any(odd) {
        return Err(RequestError::Reason { max });
    }
    let mut tx = pool.begin().await?;
    let since = OffsetDateTime::now_utc() - Duration::days(limits.request_window_days);
    let lately = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM coin_requests WHERE user_id = $1 AND created_at > $2"#,
        user,
        since
    )
    .fetch_one(&mut *tx)
    .await?;
    let id = Uuid::now_v7();
    let inserted = sqlx::query!(
        "INSERT INTO coin_requests (id, user_id, app, reason) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id) WHERE status = 'open' DO NOTHING",
        id,
        user,
        app,
        reason
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(RequestError::AlreadyOpen);
    }
    if lately >= limits.requests_per_window {
        return Err(RequestError::TooMany);
    }
    publisher
        .publish(
            &mut tx,
            bus::Message::new(ASKED, json!({ "request_id": id, "app": app }))
                .key(user.to_string())
                .correlation(id),
        )
        .await?;
    let mut params = serde_json::Map::new();
    // Only who and where: what they wrote stays in this row, so that forgetting them forgets it too.
    params.insert("person".into(), json!(user));
    let url = format!("{}/admin/store/wallet/requests/{id}", origin(config));
    params.insert("request_url".into(), json!(url));
    let message = messaging_client::MessageRequest::to_role(
        ASKED_TEMPLATE,
        config.coins.alert_role.clone(),
        params,
    )
    .correlation(id);
    publisher
        .publish(&mut tx, messaging_client::request(crate::SCHEMA, &message))
        .await?;
    tx.commit().await?;
    Ok(id)
}

fn origin(config: &Config) -> &str {
    crate::ui::origin(config)
}

/// Answers request `id`: `amount` coins, or none. `note` is a line to the person.
pub async fn answer(
    pool: &PgPool,
    publisher: &bus::Publisher,
    config: &Config,
    actor: Uuid,
    id: Uuid,
    amount: Option<i64>,
    note: &str,
) -> Result<(), RequestError> {
    let limits = &config.limits.wallet;
    let note = check_memo(note, limits.memo_chars, false)?;
    if let Some(amount) = amount {
        ledger::check_amount(amount, limits.admin_grant_max).map_err(WalletError::from)?;
    }
    let mut tx = pool.begin().await?;
    let r = sqlx::query!(
        "SELECT user_id, app, status FROM coin_requests WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(RequestError::NotFound)?;
    if r.status != "open" {
        return Err(RequestError::Answered);
    }
    let transfer = match amount {
        Some(amount) => Some(give(&mut tx, config, actor, id, r.user_id, amount).await?),
        None => None,
    };
    sqlx::query!(
        "UPDATE coin_requests
            SET status = $2, amount = $3, transfer_id = $4, answer = $5, answered_by = $6,
                answered_at = now()
          WHERE id = $1",
        id,
        if amount.is_some() {
            "given"
        } else {
            "declined"
        },
        amount,
        transfer,
        note,
        actor
    )
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Some(actor),
        "wallet.request.answer",
        json!({ "request_id": id, "user_id": r.user_id, "amount": amount, "transfer_id": transfer }),
    )
    .await?;
    publisher
        .publish(
            &mut tx,
            bus::Message::new(
                ANSWERED,
                json!({ "request_id": id, "given": amount.unwrap_or(0) }),
            )
            .key(r.user_id.to_string())
            .correlation(id),
        )
        .await?;
    let mut params = serde_json::Map::new();
    if let Some(amount) = amount {
        params.insert("amount".into(), json!(amount));
        let url = format!("{}/{}/me/tiles", origin(config), r.app);
        params.insert("app_url".into(), json!(url));
    }
    if let Some(note) = &note {
        params.insert("note".into(), json!(note));
    }
    let template = match amount {
        Some(_) => GIVEN_TEMPLATE,
        None => DECLINED_TEMPLATE,
    };
    let message =
        messaging_client::MessageRequest::new(template, vec![r.user_id], params).correlation(id);
    publisher
        .publish(&mut tx, messaging_client::request(crate::SCHEMA, &message))
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn give(
    conn: &mut PgConnection,
    config: &Config,
    actor: Uuid,
    request: Uuid,
    user: Uuid,
    amount: i64,
) -> Result<Uuid, WalletError> {
    let credited = credit(
        conn,
        TransferKind::Grant,
        user,
        amount,
        format!("request:{request}"),
        Some(MEMO),
        Some(actor),
        config.limits.wallet.balance_max,
    )
    .await?;
    Ok(credited.transfer_id)
}

/// Forgets what an erased person wrote; the coins stay in the ledger.
pub async fn forget(db: impl PgExecutor<'_>, user: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!("DELETE FROM coin_requests WHERE user_id = $1", user)
        .execute(db)
        .await?;
    Ok(())
}
