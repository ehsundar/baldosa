//! The website: BUI screens and actions for a person's devices (mosaic/docs/pairing.md §2). Every action
//! sets a state, so repeating one is harmless; an `Idempotency-Key` is accepted and not stored.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use bui::{
    ActionResult, Autocapitalise, CoinTokens, Colour, DateStyle, FormValue, Icon, Key, Params,
    Policy, Presentation, RowLeading, Screen, TextTone, Theme, Tone, build::*,
};
use bui_server::gateway::Caller;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::AppState,
    apps,
    config::Config,
    devices::{self, Device},
    error::{ActionError, ApiError, invalid},
};

/// This app's id: permissions are `mosaic.<…>`.
pub(crate) const APP: &str = "mosaic";
const ACTIONS: [&str; 4] = [
    "devices.add",
    "devices.cancel",
    "devices.rename",
    "devices.remove",
];
/// Every screen here depends on the person's devices.
const DEVICES: &str = "devices";

pub(crate) fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        insecure_media_hosts: config.insecure_media_hosts(),
    }
}

fn key() -> Key {
    Key(DEVICES.to_owned())
}

pub async fn get_root_screen(
    state: State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, Path(String::new()), headers).await
}

/// `GET /v1/ui/screens/{route…}`.
pub async fn get_screen(
    State(state): State<AppState>,
    Path(route): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(&headers)?;
    let user = Caller::from_headers(&headers)
        .ok_or(ApiError::Unauthenticated)?
        .user_id;
    let segments: Vec<&str> = route.trim_matches('/').split('/').collect();
    let id = |s: &str| s.parse::<Uuid>().map_err(|_| ApiError::NotFound);
    let screen = match segments.as_slice() {
        [""] | ["devices"] => home(&devices::of_person(&state.db, user).await?),
        ["devices", "add"] => add_sheet(),
        ["devices", d] => device_screen(&state, user, id(d)?).await?,
        ["devices", d, "rename"] => {
            let device = devices::owned(&state.db, user, id(d)?).await?;
            rename_sheet(&device, state.config.limits.devices.name)
        }
        _ => return Err(ApiError::NotFound),
    }
    .for_client(&caps);
    bui_server::documents::check(
        screen.validate(&policy(&state.config)),
        "screen",
        &screen.id,
    )
    .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(&headers, &screen)?)
}

// ---- Screens ----

fn home(devices: &[Device]) -> Screen {
    let rows = devices
        .iter()
        .map(|d| {
            row(&d.name)
                .icon(Icon::Grid)
                .subtitle(devices::show_code(&d.code))
                .action(Action::navigate(format!("/devices/{}", d.id)))
        })
        .collect();
    let add = Action::navigate_as("/devices/add", Presentation::Sheet);
    let mut screen = Screen::root("devices", "/devices")
        .title("Devices")
        .refresh_on([key()])
        .refresh_on_appear()
        .body(vec![
            list(rows)
                .empty(
                    empty_state("No devices yet")
                        .icon(Icon::Grid)
                        .message("Add your mosaic to use your apps on it.")
                        .button(button("Add a device", add.clone()).primary()),
                )
                .into(),
        ]);
    if !devices.is_empty() {
        screen = screen.footer(vec![button("Add a device", add).icon(Icon::Add).into()]);
    }
    screen
}

fn add_sheet() -> Screen {
    Screen::sheet("devices.add", "/devices/add")
        .title("Add a device")
        .body(vec![
            text("On your mosaic, open Settings, then Account. It shows a code like ABCD-EFGH.")
                .into(),
            form(
                "add",
                vec![
                    text_field("code", "Code on the device")
                        .placeholder("ABCD-EFGH")
                        .autocapitalise(Autocapitalise::Characters)
                        .required()
                        .max_len(20)
                        .into(),
                ],
            )
            .on_submit(Action::submit("devices.add"))
            .into(),
        ])
        .footer(vec![
            button("Continue", Action::submit_form("devices.add", "add"))
                .primary()
                .into(),
        ])
}

fn rename_sheet(d: &Device, max: u32) -> Screen {
    Screen::sheet("devices.rename", format!("/devices/{}/rename", d.id))
        .title("Rename")
        .body(vec![
            form(
                "rename",
                vec![
                    hidden("id", d.id.to_string()).into(),
                    text_field("name", "Name")
                        .value(&d.name)
                        .required()
                        .max_len(max)
                        .into(),
                ],
            )
            .on_submit(Action::submit("devices.rename"))
            .into(),
        ])
        .footer(vec![
            button("Save", Action::submit_form("devices.rename", "rename"))
                .primary()
                .into(),
        ])
}

fn date(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(t.format(&Rfc3339).unwrap_or_default(), DateStyle::Relative)
}

/// Digits that ran out look the same as a device that is not there or is someone else's.
fn expired(route: &str) -> Screen {
    let again = Action::navigate_as("/devices/add", Presentation::Sheet);
    Screen::push("devices.none", route)
        .title("Not paired")
        .refresh_on([key()])
        .body(vec![
            empty_state("This code no longer works")
                .icon(Icon::Clock)
                .message("Codes last ten minutes and stop after a few wrong tries.")
                .button(button("Start again", again).primary())
                .into(),
        ])
}

/// One's own device, or the digits for one that is being paired.
async fn device_screen(state: &AppState, user: Uuid, id: Uuid) -> Result<Screen, ApiError> {
    let route = format!("/devices/{id}");
    if let Some(p) = devices::pairing(&state.db, user, id).await? {
        let digits = format!("{} {}", &p.digits[..3], &p.digits[3..]);
        return Ok(Screen::push("devices.pair", route)
            .title("Enter this on your mosaic")
            .refresh_on([key()])
            .refresh_on_appear()
            .body(vec![
                title(digits).into(),
                text("On the device, choose Enter code and set these six digits. They work for ten minutes.")
                    .tone(TextTone::Secondary)
                    .into(),
            ])
            .footer(vec![
                button("I have entered it", Action::refresh([key()])).primary().into(),
                button("Cancel", Action::call("devices.cancel").param("id", id.to_string()))
                    .plain()
                    .into(),
            ]));
    }
    let d = match devices::owned(&state.db, user, id).await {
        Ok(d) => d,
        Err(ApiError::NotFound) => return Ok(expired(&route)),
        Err(e) => return Err(e),
    };
    let mut facts = vec![
        (
            "Device code".to_owned(),
            DisplayValue::text(devices::show_code(&d.code)),
        ),
        (
            "Last seen".to_owned(),
            if OffsetDateTime::now_utc() - d.last_seen_at
                < time::Duration::seconds(state.config.activity.online_secs)
            {
                DisplayValue::text("Switched on now")
            } else {
                date(d.last_seen_at)
            },
        ),
    ];
    if let Some(t) = d.paired_at {
        facts.push(("Added".to_owned(), date(t)));
    }
    if !d.firmware.is_empty() {
        facts.push(("Software".to_owned(), DisplayValue::text(&d.firmware)));
    }
    let installed: Vec<_> = apps::installed(&state.db, d.id)
        .await?
        .into_iter()
        .map(|i| {
            let version = i
                .version
                .map_or("On its way".to_owned(), |v| format!("Version {v}"));
            row(i.name)
                .leading(RowLeading::Image {
                    url: state.config.icon_url(&i.app_id),
                    alt: String::new(),
                })
                .trailing_text(version)
        })
        .collect();
    let mut body = vec![key_value(facts).into()];
    if !installed.is_empty() {
        body.push(section("Apps", vec![list(installed).into()]).into());
    }
    let remove = Action::call("devices.remove").param("id", d.id.to_string());
    Ok(Screen::push("devices.device", route)
        .title(&d.name)
        .refresh_on([key()])
        .refresh_on_appear()
        .body(body)
        .footer(vec![
            button(
                "Rename",
                Action::navigate_as(format!("/devices/{id}/rename"), Presentation::Sheet),
            )
            .into(),
            button("Remove", remove)
                .destructive()
                .confirm(
                    confirm("Remove this device?", "Remove", "Cancel")
                        .message("It is signed out at once. Someone else can add it afterwards.")
                        .destructive(),
                )
                .into(),
        ]))
}

/// `GET /v1/ui/theme`.
pub async fn get_theme(headers: HeaderMap) -> Result<Response, ApiError> {
    let theme = Theme {
        bui: bui::BUI_VERSION.to_owned(),
        version: 1,
        accent: Colour("#0A54F5".into()),
        accent_dark: Colour("#4CC3FF".into()),
        corner_radius_dp: 10,
        coin: CoinTokens {
            symbol: "¢".into(),
            name_singular: "coin".into(),
            name_plural: "coins".into(),
        },
    };
    Ok(bui_server::http::screen_json(&headers, &theme)?)
}

// ---- Actions ----

pub(crate) fn no_store(result: ActionResult) -> Response {
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(result),
    )
        .into_response()
}

/// `POST /v1/ui/actions/{action_id}`. The body is a flat JSON object (empty = `{}`).
pub async fn post_action(
    State(state): State<AppState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let caller = Caller::from_headers(&headers).ok_or(ApiError::Unauthenticated)?;
    if !ACTIONS.contains(&action.as_str()) {
        return Err(ApiError::NotFound);
    }
    if !caller.can(&bui_server::permissions::for_action(APP, &action)) {
        return Ok(no_store(ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let params = params(&body)?;
    let result = match run(&state, caller.user_id, &action, &params).await {
        Ok(r) => r,
        Err(ActionError::Invalid { field, message }) => {
            ActionResult::invalid([(field, message)], "Please check the highlighted field.")
        }
        Err(ActionError::Api(e)) => return Err(e),
    };
    bui_server::documents::check(result.validate(&policy(&state.config)), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(no_store(result))
}

/// The body of an action: a flat JSON object, or nothing.
pub(crate) fn params(body: &[u8]) -> Result<Params, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Params::new());
    }
    serde_json::from_slice(body)
        .map_err(|e| ApiError::InvalidRequest(format!("the body must be a flat JSON object: {e}")))
}

pub(crate) fn text_param<'a>(p: &'a Params, name: &str) -> Result<&'a str, ApiError> {
    match p.get(name) {
        Some(FormValue::Text(t)) => Ok(t.trim()),
        _ => Err(ApiError::InvalidRequest(format!("{name} must be a text"))),
    }
}

fn id_param(p: &Params) -> Result<Uuid, ApiError> {
    text_param(p, "id")?.parse().map_err(|_| ApiError::NotFound)
}

async fn run(
    state: &AppState,
    user: Uuid,
    action: &str,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let limits = &state.config.limits.devices;
    let db = &state.db;
    let home = || Action::navigate_as("/devices", Presentation::Root);
    let done = |message: Option<&str>, then: Action| {
        let mut r = ActionResult::ok().invalidate([key()]).then(then);
        if let Some(m) = message {
            r = r.toast(m, Tone::Positive);
        }
        r
    };
    Ok(match action {
        "devices.add" => {
            let id = devices::start_pairing(db, user, text_param(p, "code")?, limits).await?;
            done(
                None,
                Action::navigate_as(format!("/devices/{id}"), Presentation::Replace),
            )
        }
        "devices.cancel" => {
            devices::cancel_pairing(db, user, id_param(p)?).await?;
            done(None, home())
        }
        "devices.rename" => {
            let name = text_param(p, "name")?;
            let length = u32::try_from(name.chars().count()).unwrap_or(u32::MAX);
            if name.is_empty() || length > limits.name {
                return Err(invalid(
                    "name",
                    format!("Use 1 to {} characters.", limits.name),
                ));
            }
            let device = devices::owned(db, user, id_param(p)?).await?;
            devices::rename(state, user, device.id, name).await?;
            done(Some("Renamed"), Action::dismiss())
        }
        _ => {
            let device = devices::owned(db, user, id_param(p)?).await?;
            devices::release(state, &device).await?;
            done(Some("Device removed"), home())
        }
    })
}
