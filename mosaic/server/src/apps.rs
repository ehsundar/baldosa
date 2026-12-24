//! The store's apps and what is installed on which device (mosaic/docs/apps.md §7, ADR-0050).

use std::collections::BTreeMap;

use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    app::AppState,
    builtin,
    config::Environment,
    devices::Device,
    error::ApiError,
    events,
    package::{self, Checked},
};

#[derive(Debug, Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub version: i32,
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

// ---- Publishing ----

/// What publishing a package did.
#[derive(Debug, PartialEq, Eq)]
pub enum Published {
    Yes,
    /// This version is there already, just like this.
    Unchanged,
    /// This version, or a newer one, is there with other contents: raise `version`.
    Refused {
        current: i32,
    },
}

/// Puts a checked package into the store. The bucket follows over the bus.
pub async fn publish(state: &AppState, app: &Checked, system: bool) -> anyhow::Result<Published> {
    let p = &app.package;
    let mut tx = state.db.begin().await?;
    // Also when there is no row to lock yet: several processes start at once
    sqlx::query!(
        "SELECT pg_advisory_xact_lock(hashtext('mosaic.app.' || $1))",
        p.id
    )
    .execute(&mut *tx)
    .await?;
    let current = sqlx::query!(
        "SELECT version, package, system, withdrawn_at IS NOT NULL AS \"withdrawn!\" FROM apps WHERE id = $1 FOR UPDATE",
        p.id
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(c) = current {
        anyhow::ensure!(
            c.system == system,
            "{:?} is the id of another kind of app",
            p.id
        );
        if c.package == app.json || (c.withdrawn && c.version >= p.version) {
            return Ok(Published::Unchanged);
        }
        // While developing, a version changes all the time
        let replace =
            state.config.environment == Environment::Development && c.version == p.version;
        if c.version >= p.version && !replace {
            return Ok(Published::Refused { current: c.version });
        }
    }
    sqlx::query!(
        "INSERT INTO apps (id, name, summary, system, version, api, permissions, package, icon)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, summary = EXCLUDED.summary,
             version = EXCLUDED.version, api = EXCLUDED.api, permissions = EXCLUDED.permissions,
             package = EXCLUDED.package, icon = EXCLUDED.icon, published_at = now(), withdrawn_at = NULL",
        p.id,
        p.name,
        p.summary,
        system,
        p.version,
        i32::try_from(p.api)?,
        &p.permissions,
        app.json,
        app.icon
    )
    .execute(&mut *tx)
    .await?;
    events::published(&state.bus, &mut tx, &p.id, p.version, system).await?;
    tx.commit().await?;
    tracing::info!(app = %p.id, version = p.version, "published");
    Ok(Published::Yes)
}

/// Publishes our own apps, if they are newer than what is there. Without a bucket this waits for the next
/// start.
pub async fn publish_builtin(state: &AppState) -> anyhow::Result<()> {
    if !state.config.storage_on() {
        tracing::warn!("mosaic.storage has no keys: no apps are published");
        return Ok(());
    }
    for app in builtin::ALL {
        let checked = package::check(app.json, app.icon, app.system, &state.config.limits.apps)?;
        if let Published::Refused { current } = publish(state, &checked, app.system).await? {
            tracing::error!(
                app = %checked.package.id, current, compiled_in = checked.package.version,
                "not published: the store has this version with other contents, or a newer one"
            );
        }
    }
    Ok(())
}

/// Takes an app out of the store and off every device. `false` if there is no such app.
pub async fn withdraw(state: &AppState, app: &str) -> anyhow::Result<bool> {
    let mut tx = state.db.begin().await?;
    let found = sqlx::query!(
        "UPDATE apps SET withdrawn_at = now() WHERE id = $1 AND NOT system AND withdrawn_at IS NULL",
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
    Ok(true)
}

// ---- The store ----

/// What people can install.
pub async fn offered(db: &PgPool) -> Result<Vec<App>, sqlx::Error> {
    sqlx::query_as!(
        App,
        r#"SELECT id, name, summary, version, api, permissions, octet_length(package) AS "size!"
             FROM apps WHERE NOT system AND withdrawn_at IS NULL ORDER BY lower(name), id"#
    )
    .fetch_all(db)
    .await
}

pub async fn offer(db: &PgPool, id: &str) -> Result<App, ApiError> {
    sqlx::query_as!(
        App,
        r#"SELECT id, name, summary, version, api, permissions, octet_length(package) AS "size!"
             FROM apps WHERE id = $1 AND NOT system AND withdrawn_at IS NULL"#,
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
        "SELECT i.app_id, a.name, i.version FROM installs i JOIN apps a ON a.id = i.app_id
          WHERE i.device_id = $1 ORDER BY lower(a.name), a.id",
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

/// The device says what it has and what its owner deleted on it, and learns what it should have.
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
        "SELECT app_id, version FROM installs WHERE device_id = $1 ORDER BY app_id FOR UPDATE",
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
