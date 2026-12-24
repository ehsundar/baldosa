//! When devices are up (mosaic/docs/boot.md): each start is reported once, and polling for notifications keeps it alive.

use serde::Deserialize;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{app::AppState, error::ApiError, events};

/// Why the device started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    PowerOn,
    Restart,
    /// Into a new version of its system.
    Update,
    Crash,
    Other,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PowerOn => "power_on",
            Self::Restart => "restart",
            Self::Update => "update",
            Self::Crash => "crash",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub model: String,
    pub firmware: String,
    pub api: i32,
    pub reason: Reason,
    /// A version of the system that did not work.
    #[serde(default)]
    pub failed_update: Option<String>,
}

pub async fn started(state: &AppState, device: Uuid, s: &Start) -> Result<(), ApiError> {
    let max = state.config.limits.devices.firmware;
    let texts = [Some(&s.model), Some(&s.firmware), s.failed_update.as_ref()];
    if texts.into_iter().flatten().any(|t| t.chars().count() > max) {
        return Err(ApiError::InvalidRequest(format!(
            "model and versions have at most {max} characters"
        )));
    }
    let mut tx = state.db.begin().await?;
    sqlx::query!(
        "INSERT INTO device_starts (id, device_id, model, firmware, api, reason, failed_update)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        Uuid::now_v7(),
        device,
        s.model,
        s.firmware,
        s.api,
        s.reason.as_str(),
        s.failed_update
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "UPDATE devices SET firmware = $2, last_seen_at = now() WHERE id = $1",
        device,
        s.firmware
    )
    .execute(&mut *tx)
    .await?;
    let payload = serde_json::json!({
        "model": s.model, "firmware": s.firmware, "reason": s.reason.as_str(),
        "failed_update": s.failed_update,
    });
    events::device(&state.bus, &mut tx, "started", device, payload).await?;
    tx.commit().await?;
    Ok(())
}

/// The device is there, so its last start goes on. Written down once in a while, because it asks for notifications far
/// more often.
pub async fn seen(state: &AppState, device: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE device_starts SET seen_at = now()
          WHERE id = (SELECT id FROM device_starts WHERE device_id = $1
                       ORDER BY started_at DESC LIMIT 1)
            AND seen_at < now() - make_interval(secs => $2::bigint)",
        device,
        state.config.activity.touch_secs
    )
    .execute(&state.db)
    .await?;
    Ok(())
}

/// A device and its last start, for the command line.
#[derive(Debug)]
pub struct Active {
    pub code: String,
    pub name: String,
    pub firmware: String,
    pub last_seen_at: OffsetDateTime,
    pub online: bool,
    pub started_at: Option<OffsetDateTime>,
    pub reason: Option<String>,
}

/// The devices seen last.
pub async fn recent(db: &PgPool, online_secs: i64, limit: i64) -> Result<Vec<Active>, sqlx::Error> {
    sqlx::query_as!(
        Active,
        r#"SELECT d.code, d.name, d.firmware, d.last_seen_at,
                  d.last_seen_at > now() - make_interval(secs => $1::bigint) AS "online!",
                  s.started_at AS "started_at?", s.reason AS "reason?"
             FROM devices d
             LEFT JOIN LATERAL (SELECT started_at, reason FROM device_starts
                                 WHERE device_id = d.id ORDER BY started_at DESC LIMIT 1) s ON true
            ORDER BY d.last_seen_at DESC LIMIT $2"#,
        online_secs,
        limit
    )
    .fetch_all(db)
    .await
}

pub async fn prune(db: &mut PgConnection, keep_days: i32) -> Result<u64, sqlx::Error> {
    let deleted = sqlx::query!(
        "DELETE FROM device_starts WHERE seen_at < now() - make_interval(days => $1)",
        keep_days
    )
    .execute(db)
    .await?
    .rows_affected();
    Ok(deleted)
}
