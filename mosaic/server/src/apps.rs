//! The versions of apps, which of them the store offers, and what is installed on which device (mosaic/docs/apps.md §7 and §8, ADR-0050,
//! ADR-0060).

use std::collections::BTreeMap;

use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState, builtin, config::Environment, devices::Device, error::ApiError, events, package,
};

/// What an app is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Screens and nothing else ([`crate::package`]).
    Json,
    /// A native module, signed with our key ([`crate::module`]).
    C,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::C => "c",
        }
    }
}

/// The table allows only these two.
impl From<String> for Kind {
    fn from(s: String) -> Self {
        if s == "c" { Self::C } else { Self::Json }
    }
}

/// A checked version of an app, as [`upload`] keeps it.
#[derive(Debug, Clone)]
pub struct Build {
    pub id: String,
    pub version: i32,
    pub kind: Kind,
    pub name: String,
    pub summary: String,
    /// `api` of system.json for JSON, `BOX_API` for C.
    pub api: i32,
    pub permissions: Vec<String>,
    /// What devices download.
    pub package: Vec<u8>,
    /// A PNG.
    pub icon: Vec<u8>,
}

/// A version without its contents.
#[derive(Debug, Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub version: i32,
    pub kind: Kind,
    pub api: i32,
    pub permissions: Vec<String>,
    /// Of the package, in bytes.
    pub size: i32,
}

#[derive(Debug)]
pub struct Install {
    pub app_id: String,
    pub name: String,
    pub version: Option<i32>,
}

// ---- Versions ----

/// What uploading a version did.
#[derive(Debug, PartialEq, Eq)]
pub enum Uploaded {
    Yes,
    /// It is there already, just like this.
    Unchanged,
    /// It is there with other contents, and versions never change: raise `version`.
    Different,
}

async fn lock(tx: &mut PgConnection, app: &str) -> Result<(), sqlx::Error> {
    // Also when there is no row to lock yet
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtext('mosaic.app.' || $1))",
        app
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// Keeps a version. Nobody gets it before it is published. `source` is the commit it was built from.
pub async fn upload(state: &AppState, b: &Build, source: &str) -> anyhow::Result<Uploaded> {
    let mut tx = state.db.begin().await?;
    lock(&mut tx, &b.id).await?;
    let present = sqlx::query!(
        "SELECT package, icon, version = (SELECT version FROM apps WHERE id = $1) AS published
           FROM app_versions WHERE app_id = $1 AND version = $2",
        b.id,
        b.version
    )
    .fetch_optional(&mut *tx)
    .await?;
    let mut offered = false;
    if let Some(p) = present {
        if p.package == b.package && p.icon == b.icon {
            return Ok(Uploaded::Unchanged);
        }
        // While developing, a version changes all the time
        if state.config.environment != Environment::Development {
            return Ok(Uploaded::Different);
        }
        offered = p.published == Some(true);
    }
    let system = builtin::is_system(&b.id);
    sqlx::query!(
        "INSERT INTO apps (id, system) VALUES ($1, $2) ON CONFLICT (id) DO NOTHING",
        b.id,
        system
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO app_versions (app_id, version, kind, name, summary, api, permissions, package, icon, source)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (app_id, version) DO UPDATE SET kind = EXCLUDED.kind, name = EXCLUDED.name,
             summary = EXCLUDED.summary, api = EXCLUDED.api, permissions = EXCLUDED.permissions,
             package = EXCLUDED.package, icon = EXCLUDED.icon, source = EXCLUDED.source, uploaded_at = now()",
        b.id,
        b.version,
        b.kind.as_str(),
        b.name,
        b.summary,
        b.api,
        &b.permissions,
        b.package,
        b.icon,
        source
    )
    .execute(&mut *tx)
    .await?;
    events::uploaded(&state.bus, &mut tx, &b.id, b.version).await?;
    if offered {
        events::published(&state.bus, &mut tx, &b.id, b.version, system).await?;
    }
    tx.commit().await?;
    tracing::info!(app = %b.id, version = b.version, kind = b.kind.as_str(), "uploaded");
    Ok(Uploaded::Yes)
}

/// Offers a version in the store instead of the one before, which may also be a newer one. The bucket follows
/// over the bus. `by` is the admin. `false` if it was offered already.
pub async fn publish(
    state: &AppState,
    app: &str,
    version: i32,
    by: Option<Uuid>,
) -> Result<bool, ApiError> {
    let mut tx = state.db.begin().await?;
    lock(&mut tx, app).await?;
    let found = sqlx::query!(
        r#"SELECT a.system, a.version AS "offered?" FROM apps a JOIN app_versions v ON v.app_id = a.id
            WHERE a.id = $1 AND v.version = $2 FOR UPDATE OF a"#,
        app,
        version
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if found.offered == Some(version) {
        return Ok(false);
    }
    sqlx::query!(
        "UPDATE apps SET version = $2, published_at = now(), published_by = $3 WHERE id = $1",
        app,
        version,
        by
    )
    .execute(&mut *tx)
    .await?;
    events::published(&state.bus, &mut tx, app, version, found.system).await?;
    tx.commit().await?;
    tracing::info!(app, version, ?by, "published");
    Ok(true)
}

/// While developing, the apps compiled in are in the store without anybody publishing them.
pub async fn publish_builtin(state: &AppState) -> anyhow::Result<()> {
    for app in builtin::ALL {
        let checked = package::check(app.json, app.icon, app.system, &state.config.limits.apps)?;
        let build = Build::try_from(checked)?;
        upload(state, &build, "").await?;
        publish(state, &build.id, build.version, None).await?;
    }
    Ok(())
}

/// Takes an app out of the store and off every device. Its versions stay. `false` if it is not in the store.
pub async fn withdraw(state: &AppState, app: &str) -> Result<bool, ApiError> {
    let mut tx = state.db.begin().await?;
    lock(&mut tx, app).await?;
    let found = sqlx::query!(
        "UPDATE apps SET version = NULL, published_at = NULL, published_by = NULL
          WHERE id = $1 AND NOT system AND version IS NOT NULL",
        app
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !found {
        return Ok(false);
    }
    let removed = sqlx::query!(
        "DELETE FROM installs WHERE app_id = $1 RETURNING device_id, user_id",
        app
    )
    .fetch_all(&mut *tx)
    .await?;
    for i in removed {
        let payload = json!({ "user_id": i.user_id, "reason": "withdrawn" });
        events::install(
            &state.bus,
            &mut tx,
            "uninstalled",
            i.device_id,
            app,
            payload,
        )
        .await?;
    }
    events::withdrawn(&state.bus, &mut tx, app).await?;
    tx.commit().await?;
    tracing::info!(app, "withdrawn");
    Ok(true)
}

/// An app as its admins see it.
#[derive(Debug)]
pub struct Overview {
    pub id: String,
    /// Of the newest version, as everything here that is not about the offered one.
    pub name: String,
    pub newest: i32,
    pub system: bool,
    pub offered: Option<i32>,
    pub published_at: Option<OffsetDateTime>,
    /// Devices that should have it.
    pub installs: i64,
}

pub async fn overview(db: &PgPool) -> Result<Vec<Overview>, sqlx::Error> {
    sqlx::query_as!(
        Overview,
        r#"SELECT a.id, v.name, v.version AS newest, a.system, a.version AS "offered?", a.published_at,
                  (SELECT count(*) FROM installs i WHERE i.app_id = a.id) AS "installs!"
             FROM apps a
             JOIN LATERAL (SELECT name, version FROM app_versions WHERE app_id = a.id
                           ORDER BY version DESC LIMIT 1) v ON true
            ORDER BY a.system, lower(v.name), a.id"#
    )
    .fetch_all(db)
    .await
}

/// One version, for admins.
#[derive(Debug)]
pub struct Version {
    pub about: App,
    pub source: String,
    pub uploaded_at: OffsetDateTime,
}

/// All versions of an app, the newest first.
pub async fn versions(db: &PgPool, app: &str) -> Result<Vec<Version>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT app_id, name, summary, version, kind, api, permissions, octet_length(package) AS "size!",
                  source, uploaded_at
             FROM app_versions WHERE app_id = $1 ORDER BY version DESC"#,
        app
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Version {
            about: App {
                id: r.app_id,
                name: r.name,
                summary: r.summary,
                version: r.version,
                kind: r.kind.into(),
                api: r.api,
                permissions: r.permissions,
                size: r.size,
            },
            source: r.source,
            uploaded_at: r.uploaded_at,
        })
        .collect())
}

/// The numbers of all versions, by app. A release leaves these out.
pub async fn uploaded(db: &PgPool) -> Result<BTreeMap<String, Vec<i32>>, sqlx::Error> {
    let rows = sqlx::query!(
        r#"SELECT app_id, array_agg(version ORDER BY version) AS "versions!" FROM app_versions GROUP BY app_id"#
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|r| (r.app_id, r.versions)).collect())
}

// ---- The store ----

/// What people can install.
pub async fn offered(db: &PgPool) -> Result<Vec<App>, sqlx::Error> {
    sqlx::query_as!(
        App,
        r#"SELECT a.id, v.name, v.summary, v.version, v.kind, v.api, v.permissions,
                  octet_length(v.package) AS "size!"
             FROM apps a JOIN app_versions v ON v.app_id = a.id AND v.version = a.version
            WHERE NOT a.system ORDER BY lower(v.name), a.id"#
    )
    .fetch_all(db)
    .await
}

pub async fn offer(db: &PgPool, id: &str) -> Result<App, ApiError> {
    sqlx::query_as!(
        App,
        r#"SELECT a.id, v.name, v.summary, v.version, v.kind, v.api, v.permissions,
                  octet_length(v.package) AS "size!"
             FROM apps a JOIN app_versions v ON v.app_id = a.id AND v.version = a.version
            WHERE a.id = $1 AND NOT a.system"#,
        id
    )
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)
}

// ---- Installs ----

pub async fn installed(db: &PgPool, device: Uuid) -> Result<Vec<Install>, sqlx::Error> {
    sqlx::query_as!(
        Install,
        "SELECT i.app_id, v.name, i.version FROM installs i JOIN apps a ON a.id = i.app_id
           JOIN app_versions v ON v.app_id = a.id AND v.version = a.version
          WHERE i.device_id = $1 ORDER BY lower(v.name), a.id",
        device
    )
    .fetch_all(db)
    .await
}

/// Why an install did not happen.
#[derive(Debug, PartialEq, Eq)]
pub enum NotInstalled {
    TooMany,
}

/// Installing again changes nothing. The device downloads the app by itself afterwards.
pub async fn install(
    state: &AppState,
    device: Uuid,
    user: Uuid,
    app: &App,
) -> Result<Result<(), NotInstalled>, ApiError> {
    let mut tx = state.db.begin().await?;
    // The device's row is the lock, as for pairing; and it must still be this person's
    sqlx::query!(
        "SELECT id FROM devices WHERE id = $1 AND owner_id = $2 FOR UPDATE",
        device,
        user
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let new = sqlx::query!(
        "INSERT INTO installs (device_id, app_id, user_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        device,
        app.id,
        user
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if new {
        let n = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!" FROM installs WHERE device_id = $1"#,
            device
        )
        .fetch_one(&mut *tx)
        .await?;
        if n > state.config.limits.apps.per_device {
            return Ok(Err(NotInstalled::TooMany));
        }
        let payload = json!({ "user_id": user, "version": app.version });
        events::install(&state.bus, &mut tx, "installed", device, &app.id, payload).await?;
        tx.commit().await?;
    }
    Ok(Ok(()))
}

/// Removing what is not installed changes nothing.
pub async fn uninstall(state: &AppState, device: Uuid, app: &str) -> Result<(), ApiError> {
    let mut tx = state.db.begin().await?;
    let gone = sqlx::query!(
        "DELETE FROM installs WHERE device_id = $1 AND app_id = $2 RETURNING user_id",
        device,
        app
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(i) = gone {
        let payload = json!({ "user_id": i.user_id, "reason": "removed" });
        events::install(&state.bus, &mut tx, "uninstalled", device, app, payload).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// The apps a device should have, sorted.
pub async fn wanted(db: &PgPool, device: Uuid) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT app_id FROM installs WHERE device_id = $1 ORDER BY app_id COLLATE "C""#,
        device
    )
    .fetch_all(db)
    .await
}

/// Another text for another list of apps. Devices compare it, to notice what was done on the website.
pub fn revision(wanted: &[String]) -> String {
    let hash = Sha256::digest(wanted.join(","));
    hash[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// The device says what it has and what its owner deleted on it, and learns what it should have. What was done on
/// the device comes first: a deletion there also undoes an install on the website that came after it (ADR-0060).
pub async fn sync(
    state: &AppState,
    device: &Device,
    has: &BTreeMap<String, i32>,
    removed: &[String],
) -> Result<Vec<String>, ApiError> {
    for app in removed {
        uninstall(state, device.id, app).await?;
    }
    let mut tx = state.db.begin().await?;
    let wanted = sqlx::query!(
        "SELECT app_id, version FROM installs WHERE device_id = $1 ORDER BY app_id COLLATE \"C\" FOR UPDATE",
        device.id
    )
    .fetch_all(&mut *tx)
    .await?;
    for i in &wanted {
        let Some(&version) = has.get(&i.app_id).filter(|v| Some(**v) != i.version) else {
            continue;
        };
        sqlx::query!(
            "UPDATE installs SET version = $3 WHERE device_id = $1 AND app_id = $2",
            device.id,
            i.app_id,
            version
        )
        .execute(&mut *tx)
        .await?;
        let payload = json!({ "from": i.version, "to": version });
        events::install(
            &state.bus, &mut tx, "updated", device.id, &i.app_id, payload,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(wanted.into_iter().map(|i| i.app_id).collect())
}
