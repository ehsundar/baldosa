//! Notifications on devices (mosaic/docs/notifications.md, ADR-0053). Devices ask for them; the table is what
//! waits and the history. They come from messaging (`messaging.device.notify`) and from mosaic itself
//! (`mosaic.notification.requested`), both over the bus (`jobs`).

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    app::AppState,
    config::{Config, NotificationLimits},
    devices::{self, Device},
    error::ApiError,
    events,
};

/// What the device plays: the names of `system.sound.play`, and `none`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    #[default]
    Notice,
    Up,
    Down,
    Tick,
    None,
}

impl Sound {
    fn as_str(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Up => "up",
            Self::Down => "down",
            Self::Tick => "tick",
            Self::None => "none",
        }
    }
}

/// What a device shows. A tap opens `route` of `app`; `home` is the launcher, for what is the system's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub app: String,
    pub route: String,
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub sound: Sound,
}

/// Whose devices, exactly one of these. Devices are ids, not codes: an erased device gets a new code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    Devices(Vec<Uuid>),
    /// Only while the device is theirs.
    Users(Vec<Uuid>),
    /// Devices with this app. One of the system's own is on all of them.
    App(String),
    /// `{"everyone": true}`.
    Everyone(bool),
}

/// Why a notification is not one. Trying again does not help.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the title has 1 to {max} characters, not {got}")]
    Title { got: usize, max: usize },
    #[error("the text has at most {max} characters, not {got}")]
    Text { got: usize, max: usize },
    #[error("the route {route:?} does not begin with `/`, or is longer than {max} bytes")]
    Route { route: String, max: usize },
    #[error("mosaic has no app {0:?} published")]
    App(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl Notification {
    fn check(&self, limits: &NotificationLimits) -> Result<(), Refused> {
        let (title, text) = (self.title.chars().count(), self.text.chars().count());
        if title == 0 || title > limits.title {
            return Err(Refused::Title {
                got: title,
                max: limits.title,
            });
        }
        if text > limits.text {
            return Err(Refused::Text {
                got: text,
                max: limits.text,
            });
        }
        if !self.route.starts_with('/') || self.route.len() > limits.route_bytes {
            return Err(Refused::Route {
                route: self.route.clone(),
                max: limits.route_bytes,
            });
        }
        Ok(())
    }
}

/// Whether a published app is one of the system's own.
async fn is_system(db: &mut PgConnection, app: &str) -> Result<bool, Error> {
    let system = sqlx::query_scalar!(
        "SELECT system FROM apps WHERE id = $1 AND withdrawn_at IS NULL",
        app
    )
    .fetch_optional(db)
    .await?;
    Ok(system.ok_or_else(|| Refused::App(app.to_owned()))?)
}

/// Everything that can be wrong with a notification and its audience. Returns whether every device gets it.
async fn check(
    db: &mut PgConnection,
    config: &Config,
    n: &Notification,
    to: &Audience,
) -> Result<bool, Error> {
    n.check(&config.limits.notifications)?;
    is_system(db, &n.app).await?;
    match to {
        Audience::App(app) => is_system(db, app).await,
        Audience::Everyone(everyone) => Ok(*everyone),
        Audience::Devices(_) | Audience::Users(_) => Ok(false),
    }
}

/// Puts a notification down for every device of the audience, and says for how many. The same `request` again
/// adds none to a device that has it.
pub async fn add(
    db: &mut PgConnection,
    config: &Config,
    request: Uuid,
    n: &Notification,
    to: &Audience,
) -> Result<u64, Error> {
    let every_device = check(db, config, n, to).await?;
    let (mut devices, mut users, mut app) = (&[][..], &[][..], None);
    match to {
        Audience::Devices(ids) => devices = ids,
        Audience::Users(ids) => users = ids,
        Audience::App(id) => app = Some(id.as_str()),
        Audience::Everyone(_) => {}
    }
    // Only one part of the union finds anything
    let added = sqlx::query!(
        "INSERT INTO notifications
             (device_id, user_id, request_id, app_id, route, title, body, sound, expires_at)
         SELECT a.device_id, a.user_id, $1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7::bigint)
           FROM (SELECT id AS device_id, NULL::uuid AS user_id FROM devices WHERE id = ANY($8::uuid[])
                 UNION ALL
                 SELECT id, owner_id FROM devices WHERE owner_id = ANY($9::uuid[])
                 UNION ALL
                 SELECT device_id, NULL FROM installs WHERE app_id = $10 AND NOT $11::bool
                 UNION ALL
                 SELECT id, NULL FROM devices WHERE $11::bool) a
         ON CONFLICT (device_id, request_id) DO NOTHING",
        request,
        n.app,
        n.route,
        n.title,
        n.text,
        n.sound.as_str(),
        config.notifications.ttl_secs,
        devices,
        users,
        app,
        every_device
    )
    .execute(db)
    .await?
    .rows_affected();
    Ok(added)
}

/// Asks for a notification over the bus, now or at a time; the message's id is the request's. What is wrong
/// with it is said here, not by a dead delivery later.
pub async fn request(
    state: &AppState,
    n: &Notification,
    to: &Audience,
    at: Option<OffsetDateTime>,
) -> anyhow::Result<Uuid> {
    let mut tx = state.db.begin().await?;
    check(&mut tx, &state.config, n, to).await?;
    let id = events::notification_requested(&state.bus, &mut tx, n, to, at).await?;
    tx.commit().await?;
    Ok(id)
}

/// The devices that show these codes, typed in any way people type them.
pub async fn devices_with_codes(db: &PgPool, typed: &[String]) -> anyhow::Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(typed.len());
    for code in typed {
        let id = sqlx::query_scalar!(
            "SELECT id FROM devices WHERE code = $1",
            devices::read_code(code)
        )
        .fetch_optional(db)
        .await?;
        ids.push(id.ok_or_else(|| anyhow::anyhow!("no device shows the code {code:?}"))?);
    }
    Ok(ids)
}

// ---- The device ----

/// A notification as the device gets it.
#[derive(Debug, Serialize)]
pub struct Waiting {
    pub id: Uuid,
    pub app: String,
    pub route: String,
    pub title: String,
    pub text: String,
    pub sound: String,
}

/// Records what the device has shown and what was opened on it. Ids that are not its own do nothing.
pub async fn report(
    state: &AppState,
    device: Uuid,
    shown: &[Uuid],
    opened: &[Uuid],
) -> Result<(), ApiError> {
    if shown.is_empty() && opened.is_empty() {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    let first = sqlx::query!(
        r#"UPDATE notifications n SET opened_at = now(), shown_at = coalesce(n.shown_at, now())
             FROM devices d
            WHERE d.id = n.device_id AND n.device_id = $1 AND n.id = ANY($2) AND n.opened_at IS NULL
           RETURNING n.id, n.app_id, n.request_id, coalesce(n.user_id, d.owner_id) AS user_id"#,
        device,
        opened
    )
    .fetch_all(&mut *tx)
    .await?;
    for n in first {
        let event = events::Opened {
            notification_id: n.id,
            device_id: device,
            user_id: n.user_id,
            app_id: n.app_id,
            request_id: n.request_id,
        };
        events::notification_opened(&state.bus, &mut tx, &event).await?;
    }
    sqlx::query!(
        "UPDATE notifications SET shown_at = now()
          WHERE device_id = $1 AND id = ANY($2) AND shown_at IS NULL",
        device,
        shown
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// What the device is still to show, the oldest first. A person's notifications only while the device is theirs,
/// as it is now and not as it was when the request came in.
pub async fn waiting(state: &AppState, device: &Device) -> Result<Vec<Waiting>, sqlx::Error> {
    sqlx::query_as!(
        Waiting,
        "SELECT n.id, n.app_id AS app, n.route, n.title, n.body AS text, n.sound
           FROM notifications n JOIN devices d ON d.id = n.device_id
          WHERE n.device_id = $1 AND n.shown_at IS NULL AND n.expires_at > now()
            AND (n.user_id IS NULL OR n.user_id = d.owner_id)
          ORDER BY n.created_at, n.id LIMIT $2",
        device.id,
        state.config.limits.notifications.per_poll
    )
    .fetch_all(&state.db)
    .await
}

/// Deletes what is older than the history goes back.
pub async fn prune(db: &mut PgConnection, keep_days: i32) -> Result<u64, sqlx::Error> {
    let deleted = sqlx::query!(
        "DELETE FROM notifications WHERE created_at < now() - make_interval(days => $1)",
        keep_days
    )
    .execute(db)
    .await?
    .rows_affected();
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn notification(title: usize, text: usize, route: &str) -> Notification {
        Notification {
            app: "home".into(),
            route: route.into(),
            // Characters count, not bytes
            title: "é".repeat(title),
            text: "é".repeat(text),
            sound: Sound::Notice,
        }
    }

    #[test]
    fn lengths_and_routes() {
        let limits = Config::defaults().unwrap().limits.notifications;
        let check = |title, text, route: &str| notification(title, text, route).check(&limits);
        let longest = format!("/{}", "a".repeat(126));
        assert_eq!(check(1, 0, "/"), Ok(()));
        assert_eq!(check(60, 180, &longest), Ok(()));
        for title in [0, 61] {
            assert!(matches!(check(title, 0, "/"), Err(Refused::Title { .. })));
        }
        assert!(matches!(check(1, 181, "/"), Err(Refused::Text { .. })));
        for route in ["", "timer", &format!("{longest}a")] {
            assert!(matches!(check(1, 0, route), Err(Refused::Route { .. })));
        }
    }

    #[test]
    fn payloads() {
        let read = serde_json::from_value::<Notification>;
        let n = read(json!({ "app": "home", "route": "/", "title": "Hello" })).unwrap();
        assert_eq!((n.text.as_str(), n.sound), ("", Sound::Notice));
        let n = json!({ "app": "home", "route": "/", "title": "Hello", "sound": "gong" });
        assert!(read(n).is_err());
        for sound in Sound::value_variants() {
            assert_eq!(serde_json::to_value(sound).unwrap(), sound.as_str());
        }

        let audience = serde_json::from_value::<Audience>;
        assert_eq!(
            audience(json!({ "everyone": true })).unwrap(),
            Audience::Everyone(true)
        );
        assert_eq!(
            audience(json!({ "app": "timer" })).unwrap(),
            Audience::App("timer".into())
        );
        for wrong in [
            json!({}),
            json!({ "everyone": true, "app": "timer" }),
            json!({ "x": 1 }),
        ] {
            assert!(audience(wrong).is_err());
        }
    }
}
