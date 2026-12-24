//! What a device calls (mosaic/docs/pairing.md §3, mosaic/docs/apps.md §7, mosaic/docs/notifications.md §3). It signs its requests with
//! `X-Mosaic-Device: <hardware id>:<secret>`; the gateway passes that on and adds no person, because the
//! device sends no access token here.

use std::collections::BTreeMap;

use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    activity,
    app::AppState,
    apps,
    devices::{self, Device, Registration},
    error::ApiError,
    notifications::{self, Waiting},
};

pub const HEADER: &str = "x-mosaic-device";
const COUNTRY_HEADER: &str = "cf-ipcountry";
/// A secret is 32 random bytes in hexadecimal.
const SECRET_LENGTH: usize = 64;

/// The device that is calling.
pub struct Calling(pub Device);

impl FromRequestParts<AppState> for Calling {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let credentials = parts
            .headers
            .get(HEADER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(':'));
        let device = match credentials {
            Some((id, secret)) => devices::authenticate(&state.db, id, secret).await?,
            None => None,
        };
        device.map(Self).ok_or(ApiError::Refused(
            StatusCode::UNAUTHORIZED,
            "unknown_device",
            "Register the device first.",
        ))
    }
}

/// Never cached: every answer here is about one device, now.
fn answer(value: impl Serialize) -> Response {
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(value),
    )
        .into_response()
}

#[derive(Serialize)]
struct Shown {
    /// As the device shows it: `ABCD-EFGH`.
    code: String,
    name: String,
    /// Who it is paired with, or null.
    owner: Option<String>,
    /// Where packages are: `<packages>/<app>/app.json`. A URL, or a path on the address the device called.
    packages: String,
    /// Which version of the system there is (mosaic/docs/firmware.md), as a URL or path like that.
    firmware: String,
    /// Where the request came from, for the device's time zone (mosaic/docs/time.md). Not stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    country: Option<String>,
}

/// Cloudflare's country of the client, two capitals. It says `XX` if it does not know and `T1` for Tor.
fn country(headers: &HeaderMap) -> Option<String> {
    let code = headers.get(COUNTRY_HEADER)?.to_str().ok()?;
    let known = code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()) && code != "XX";
    known.then(|| code.to_owned())
}

async fn shown(state: &AppState, d: &Device) -> Shown {
    let owner = match d.owner_id {
        Some(id) => Some(owner_name(state, id).await),
        None => None,
    };
    Shown {
        code: devices::show_code(&d.code),
        name: d.name.clone(),
        owner,
        packages: state.config.device_packages(),
        firmware: state.config.device_url(&state.config.latest_firmware_key()),
        country: None,
    }
}

/// Only for display, so it must not fail the request.
async fn owner_name(state: &AppState, user: Uuid) -> String {
    match state.identity.person(user).await {
        Ok(Some(p)) => bui_server::gateway::display_name(p.name.as_deref(), &p.email),
        Ok(None) => "someone".to_owned(),
        Err(e) => {
            tracing::warn!(error = %e, "could not read the owner's name");
            "you".to_owned()
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Register {
    hardware_id: String,
    secret: String,
    #[serde(default)]
    firmware: String,
}

fn is_hex(s: &str, length: usize) -> bool {
    s.len() == length && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `POST /v1/devices`: every start of a device; the first one registers it.
pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(r): Json<Register>,
) -> Result<Response, ApiError> {
    let limits = &state.config.limits.devices;
    if !is_hex(&r.hardware_id, 12)
        || !is_hex(&r.secret, SECRET_LENGTH)
        || r.firmware.chars().count() > limits.firmware
    {
        return Err(ApiError::InvalidRequest(
            "hardware_id is 12 and secret 64 lower-case hexadecimal digits; firmware is short"
                .into(),
        ));
    }
    let registration = Registration {
        hardware_id: &r.hardware_id,
        secret: &r.secret,
        firmware: &r.firmware,
    };
    let device = devices::register(&state, &registration).await?;
    Ok(answer(Shown {
        country: country(&headers),
        ..shown(&state, &device).await
    }))
}

/// `GET /v1/device`.
pub async fn show(State(state): State<AppState>, Calling(d): Calling) -> Response {
    answer(shown(&state, &d).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    digits: String,
}

/// `POST /v1/device/pairing`: the digits from the website, entered on the device.
pub async fn pair(
    State(state): State<AppState>,
    Calling(mut d): Calling,
    Json(p): Json<Pair>,
) -> Result<Response, ApiError> {
    d.owner_id = Some(devices::finish_pairing(&state, &d, &p.digits).await?);
    Ok(answer(shown(&state, &d).await))
}

/// `DELETE /v1/device/pairing`: the device lets go of its owner.
pub async fn release(
    State(state): State<AppState>,
    Calling(d): Calling,
) -> Result<StatusCode, ApiError> {
    devices::release(&state, &d).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/device/token`: a short-lived access token of the owner's, for this device.
pub async fn token(
    State(state): State<AppState>,
    Calling(d): Calling,
) -> Result<Response, ApiError> {
    Ok(answer(devices::access_token(&state, &d).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sync {
    /// The versions of the apps it has, without the system's own.
    installed: BTreeMap<String, i32>,
    /// What was deleted on the device since the last time.
    #[serde(default)]
    removed: Vec<String>,
}

/// `POST /v1/device/apps`: the apps a paired device should have. `revision` is what [`notifications`] says as `apps`.
pub async fn sync_apps(
    State(state): State<AppState>,
    Calling(d): Calling,
    Json(s): Json<Sync>,
) -> Result<Response, ApiError> {
    if d.owner_id.is_none() {
        return Err(ApiError::Refused(
            StatusCode::CONFLICT,
            "not_paired",
            "Pair the device first.",
        ));
    }
    let wanted = apps::sync(&state, &d, &s.installed, &s.removed).await?;
    let revision = apps::revision(&wanted);
    Ok(answer(
        serde_json::json!({ "apps": wanted, "revision": revision }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Ids of notifications it has shown, and of those that were tapped. It repeats them until this answers.
    #[serde(default)]
    shown: Vec<Uuid>,
    #[serde(default)]
    opened: Vec<Uuid>,
}

#[derive(Serialize)]
struct Notifications {
    notifications: Vec<Waiting>,
    /// When to ask again.
    poll_secs: u32,
    battery_poll_secs: u32,
    /// Another text once the apps it should have are others: someone chose them on the website. Null without an owner.
    apps: Option<String>,
}

/// `POST /v1/device/starts`: once after every start, when there is a network. With or without an owner.
pub async fn started(
    State(state): State<AppState>,
    Calling(d): Calling,
    Json(s): Json<activity::Start>,
) -> Result<StatusCode, ApiError> {
    activity::started(&state, d.id, &s).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/device/notifications`: what it has shown, and what it is to show. With or without an owner.
pub async fn notifications(
    State(state): State<AppState>,
    Calling(d): Calling,
    Json(r): Json<Report>,
) -> Result<Response, ApiError> {
    let max = state.config.limits.notifications.report_ids;
    if r.shown.len() > max || r.opened.len() > max {
        return Err(ApiError::InvalidRequest(format!(
            "at most {max} ids in shown and in opened"
        )));
    }
    activity::seen(&state, d.id).await?;
    notifications::report(&state, d.id, &r.shown, &r.opened).await?;
    let apps = match d.owner_id {
        Some(_) => Some(apps::revision(&apps::wanted(&state.db, d.id).await?)),
        None => None,
    };
    Ok(answer(Notifications {
        apps,
        notifications: notifications::waiting(&state, &d).await?,
        poll_secs: state.config.notifications.poll_secs,
        battery_poll_secs: state.config.notifications.battery_poll_secs,
    }))
}
