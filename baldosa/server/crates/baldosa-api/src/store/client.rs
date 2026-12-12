//! Baldosa's calls to the store's internal wallet API (`docs/20-store-contract.md` "App → store" and
//! "Ledger migration"): holds, captures, releases, balances, app grants and the one-off import.
//!
//! Every call is signed like the store's calls to us (`Store-Subscriber: {store.subscriber_id}`,
//! `Store-Signature` over the raw body, the empty string for a `GET`) and carries an
//! `Idempotency-Key` when it changes state. Calls time out after `limits.store.wallet_timeout_secs`
//! and read at most `limits.store.wallet_response_bytes` of a response.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{config::Config, store::signature};

/// Why a wallet call did not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WalletError {
    /// `402`: the member's spendable balance is below the amount.
    #[error("insufficient funds: balance {balance}")]
    InsufficientFunds { balance: i64 },
    /// `409 hold_released`: the store released the hold (expiry, or a release) before the capture.
    #[error("the hold was already released")]
    HoldReleased,
    /// `409 hold_captured`: a release of a captured hold.
    #[error("the hold was already captured")]
    HoldCaptured,
    /// `409 idempotency_conflict`: the key was used for a different request.
    #[error("the idempotency key was used for a different request")]
    IdempotencyConflict,
    /// `404`: the store knows no such hold.
    #[error("not found")]
    NotFound,
    /// `400` / `422`: the store refused the request for good (a ledger rule, a negative balance in an
    /// import, invalid input).
    #[error("refused by the store: {0}")]
    Refused(String),
    /// Network error, timeout, `401`, `5xx` or an unreadable answer: worth retrying.
    #[error("store unavailable: {0}")]
    Unavailable(String),
}

impl WalletError {
    /// Whether retrying the same call later may succeed.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }
}

/// A placed hold.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Hold {
    pub hold_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    /// The member's spendable balance after the hold.
    pub balance_after: i64,
}

/// An applied app grant.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Granted {
    pub transfer_id: Uuid,
    pub balance_after: i64,
}

/// Kinds of app grants (`POST /internal/wallet/grants`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantKind {
    Welcome,
    Grant,
    Voucher,
}

impl GrantKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::Grant => "grant",
            Self::Voucher => "voucher",
        }
    }
}

/// One transfer of the ledger migration (`POST /internal/wallet/import`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportTransfer {
    pub source_id: String,
    pub kind: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub user_id: Uuid,
    pub amount: i64,
    /// `credit` (mint → member) or `debit` (member → revenue).
    pub direction: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
}

/// The store's answer to an import batch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Imported {
    pub imported: u64,
    pub already: u64,
    #[serde(default)]
    pub balances: std::collections::BTreeMap<Uuid, i64>,
}

/// One voucher of the migration (`POST /internal/wallet/import-vouchers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportVoucher {
    pub source_id: String,
    /// Lowercase hex SHA-256 of the normalised code.
    pub code_hash: String,
    pub amount: i64,
    pub max_redemptions: i32,
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    pub disabled: bool,
    pub redemptions: Vec<ImportRedemption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportRedemption {
    pub user_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub redeemed_at: OffsetDateTime,
}

/// The store's answer to a voucher import batch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VouchersImported {
    pub imported: u64,
    pub already: u64,
}

/// The wallet's ledger check (`GET /internal/wallet/check`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WalletCheck {
    pub ok: bool,
    #[serde(default)]
    pub issued: i64,
    #[serde(default)]
    pub held: i64,
    #[serde(default)]
    pub spent: i64,
    #[serde(default)]
    pub members_total: i64,
}

/// The `Idempotency-Key` of an import batch: `{what}:{hex SHA-256 of the body}`, so the same batch
/// gets the same key and a differently cut batch (another batch size) a different one.
pub fn batch_key(what: &str, body: &Value) -> String {
    let digest = Sha256::digest(body.to_string().as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{what}:{hex}")
}

/// The store's internal API, signed as Baldosa. Cheap to clone.
#[derive(Clone)]
pub struct StoreClient {
    base: String,
    secret: String,
    subscriber: String,
    max_body: usize,
    /// The HTTP client, or why there is none: a misconfigured wallet (`Config::wallet_problems`) or a
    /// client that could not be built. Then every call fails with [`WalletError::Unavailable`] and
    /// nothing else in Baldosa is affected.
    http: Result<reqwest::Client, String>,
}

impl std::fmt::Debug for StoreClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreClient")
            .field("base", &self.base)
            .field("subscriber", &self.subscriber)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    balance: Option<i64>,
    #[serde(default)]
    source_id: Option<Value>,
}

impl StoreClient {
    /// Builds the client once (at start-up). Never fails: when the wallet is misconfigured, or the HTTP
    /// client cannot be built (never one without the timeout), the client answers every call with
    /// [`WalletError::Unavailable`] saying why.
    pub fn new(config: &Config) -> Self {
        let problems = config.store_problems().wallet;
        let http = if problems.is_empty() {
            let timeout = Duration::from_secs(config.limits.store.wallet_timeout_secs);
            reqwest::Client::builder()
                .timeout(timeout)
                .connect_timeout(timeout)
                .build()
                .map_err(|e| format!("building the store's HTTP client: {e}"))
        } else {
            Err(format!(
                "the store wallet is misconfigured: {}",
                problems.join("; ")
            ))
        };
        Self {
            base: config.store.internal_url.trim_end_matches('/').to_owned(),
            secret: config.store.secret.clone(),
            subscriber: config.store.subscriber_id.clone(),
            max_body: config.limits.store.wallet_response_bytes,
            http,
        }
    }

    /// Why this client cannot call the store, if it cannot.
    pub fn problem(&self) -> Option<&str> {
        self.http.as_ref().err().map(String::as_str)
    }

    /// One signed call; the decoded `200` body or the mapped error.
    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        idempotency_key: Option<&str>,
    ) -> Result<T, WalletError> {
        let unavailable = |e: &dyn std::fmt::Display| WalletError::Unavailable(e.to_string());
        let http = self
            .http
            .as_ref()
            .map_err(|p| WalletError::Unavailable(p.clone()))?;
        let bytes = match body {
            Some(b) => serde_json::to_vec(b).map_err(|e| unavailable(&e))?,
            None => Vec::new(),
        };
        let t = OffsetDateTime::now_utc().unix_timestamp();
        let sig = signature::sign(&self.secret, t, method.as_str(), path, &bytes)
            .map_err(|e| unavailable(&e))?;
        let mut req = http
            .request(method, format!("{}{path}", self.base))
            .header(signature::SUBSCRIBER_HEADER, &self.subscriber)
            .header(signature::HEADER, sig);
        if let Some(k) = idempotency_key {
            req = req.header("idempotency-key", k);
        }
        if body.is_some() {
            req = req
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(bytes);
        }
        let mut resp = req.send().await.map_err(|e| unavailable(&e))?;
        let status = resp.status();
        let mut buf = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| unavailable(&e))? {
            if buf.len() + chunk.len() > self.max_body {
                return Err(WalletError::Unavailable(format!(
                    "the store's answer to {path} is larger than {} bytes",
                    self.max_body
                )));
            }
            buf.extend_from_slice(&chunk);
        }
        if status == StatusCode::OK {
            return serde_json::from_slice(&buf).map_err(|e| {
                WalletError::Unavailable(format!("unreadable answer to {path}: {e}"))
            });
        }
        let err: ErrorBody = serde_json::from_slice(&buf).unwrap_or(ErrorBody {
            error: String::new(),
            message: None,
            balance: None,
            source_id: None,
        });
        Err(match (status, err.error.as_str()) {
            (StatusCode::PAYMENT_REQUIRED, _) => WalletError::InsufficientFunds {
                balance: err.balance.unwrap_or(0),
            },
            (StatusCode::CONFLICT, "hold_released") => WalletError::HoldReleased,
            (StatusCode::CONFLICT, "hold_captured") => WalletError::HoldCaptured,
            (StatusCode::CONFLICT, "idempotency_conflict") => WalletError::IdempotencyConflict,
            // A voucher code already taken by another voucher in the store: permanent.
            (StatusCode::CONFLICT, "code_taken") => {
                WalletError::Refused(err.message.unwrap_or_else(|| "code_taken".to_owned()))
            }
            (StatusCode::NOT_FOUND, _) => WalletError::NotFound,
            (StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY, code) => {
                let mut m = err.message.unwrap_or_else(|| code.to_owned());
                if let Some(id) = err.source_id {
                    m = format!("{m} (source_id {id})");
                }
                WalletError::Refused(m)
            }
            (s, code) => WalletError::Unavailable(format!("{path}: status {s} {code}")),
        })
    }

    /// `POST /internal/wallet/holds`: reserves `amount` of the member's coins.
    pub async fn place_hold(
        &self,
        user: Uuid,
        amount: i64,
        idempotency_key: &str,
        memo: &str,
    ) -> Result<Hold, WalletError> {
        let body = json!({
            "user_id": user, "amount": amount, "idempotency_key": idempotency_key, "memo": memo,
        });
        self.call(
            Method::POST,
            "/internal/wallet/holds",
            Some(&body),
            Some(idempotency_key),
        )
        .await
    }

    async fn settle(&self, hold: Uuid, how: &str) -> Result<(), WalletError> {
        let _: Value = self
            .call(
                Method::POST,
                &format!("/internal/wallet/holds/{hold}/{how}"),
                Some(&json!({})),
                Some(&format!("{how}:{hold}")),
            )
            .await?;
        Ok(())
    }

    /// `POST /internal/wallet/holds/{id}/capture` (idempotent).
    pub async fn capture(&self, hold: Uuid) -> Result<(), WalletError> {
        self.settle(hold, "capture").await
    }

    /// `POST /internal/wallet/holds/{id}/release` (idempotent).
    pub async fn release(&self, hold: Uuid) -> Result<(), WalletError> {
        self.settle(hold, "release").await
    }

    /// `GET /internal/wallet/users/{id}`: the member's spendable balance (0 for an unknown user).
    pub async fn balance(&self, user: Uuid) -> Result<i64, WalletError> {
        #[derive(Deserialize)]
        struct B {
            balance: i64,
        }
        let b: B = self
            .call(
                Method::GET,
                &format!("/internal/wallet/users/{user}"),
                None,
                None,
            )
            .await?;
        Ok(b.balance)
    }

    /// `POST /internal/wallet/grants`: mint → member (welcome bonus, admin grant).
    pub async fn grant(
        &self,
        user: Uuid,
        amount: i64,
        kind: GrantKind,
        idempotency_key: &str,
        memo: Option<&str>,
    ) -> Result<Granted, WalletError> {
        let body = json!({
            "user_id": user, "amount": amount, "kind": kind.as_str(),
            "idempotency_key": idempotency_key, "memo": memo,
        });
        self.call(
            Method::POST,
            "/internal/wallet/grants",
            Some(&body),
            Some(idempotency_key),
        )
        .await
    }

    /// `POST /internal/wallet/import`: one batch of the ledger migration, applied in order.
    pub async fn import(&self, transfers: &[ImportTransfer]) -> Result<Imported, WalletError> {
        let body = json!({ "source": "baldosa", "transfers": transfers });
        let key = batch_key("import", &body);
        self.call(
            Method::POST,
            "/internal/wallet/import",
            Some(&body),
            Some(&key),
        )
        .await
    }

    /// `POST /internal/wallet/import-vouchers`.
    pub async fn import_vouchers(
        &self,
        vouchers: &[ImportVoucher],
    ) -> Result<VouchersImported, WalletError> {
        let body = json!({ "source": "baldosa", "vouchers": vouchers });
        let key = batch_key("import-vouchers", &body);
        self.call(
            Method::POST,
            "/internal/wallet/import-vouchers",
            Some(&body),
            Some(&key),
        )
        .await
    }

    /// `GET /internal/wallet/check`: the wallet's own ledger check.
    pub async fn check(&self) -> Result<WalletCheck, WalletError> {
        self.call(Method::GET, "/internal/wallet/check", None, None)
            .await
    }
}
