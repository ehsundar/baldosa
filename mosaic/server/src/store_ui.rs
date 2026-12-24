//! The app store on the device: BUI screens and actions for the package `store` (mosaic/docs/apps.md §7).
//! A request says who is asking twice: which device (`X-Mosaic-Device`) and, through the gateway, which
//! person. The device must be paired with that person.

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use bui::{Action, ActionResult, Align, Icon, Key, RowLeading, Screen, TextTone, Tone, build::*};
use bui_server::gateway::Caller;

use crate::{
    app::AppState,
    apps::{self, App, NotInstalled},
    device_api::Calling,
    devices::Device,
    error::ApiError,
    package,
    ui::{APP, no_store, params, policy, text_param},
};

/// The system the calling device has, as in a package's `api`.
const API_HEADER: &str = "x-mosaic-api";
/// Every screen here depends on what is installed.
const INSTALLS: &str = "installs";

fn key() -> Key {
    Key(INSTALLS.to_owned())
}

/// The person, if the device is theirs. A device that was released meanwhile learns it here.
fn owner(headers: &HeaderMap, device: &Device) -> Result<Caller, ApiError> {
    let caller = Caller::from_headers(headers).ok_or(ApiError::Unauthenticated)?;
    if device.owner_id != Some(caller.user_id) {
        return Err(ApiError::Refused(
            StatusCode::CONFLICT,
            "not_paired",
            "Pair the device first.",
        ));
    }
    Ok(caller)
}

pub async fn get_root_screen(
    state: State<AppState>,
    device: Calling,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    get_screen(state, device, Path(String::new()), headers).await
}

/// `GET /v1/device/ui/screens/{route…}`.
pub async fn get_screen(
    State(state): State<AppState>,
    Calling(device): Calling,
    Path(route): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    owner(&headers, &device)?;
    let caps = bui_server::http::capabilities(&headers)?;
    let api = headers
        .get(API_HEADER)
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(1);
    let installed = apps::installed(&state.db, device.id).await?;
    let has = |app: &App| installed.iter().any(|i| i.app_id == app.id);
    let segments: Vec<&str> = route.trim_matches('/').split('/').collect();
    let screen = match segments.as_slice() {
        [""] => home(&state, &apps::offered(&state.db).await?, has),
        ["apps", id] => {
            let app = apps::offer(&state.db, id).await?;
            let installed = has(&app);
            details(&state, &app, installed, api)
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

fn home(state: &AppState, offered: &[App], installed: impl Fn(&App) -> bool) -> Screen {
    let rows = offered
        .iter()
        .map(|app| {
            let r = row(&app.name)
                .leading(RowLeading::Image {
                    url: state.config.icon_url(&app.id),
                    alt: String::new(),
                })
                .subtitle(&app.summary)
                .action(Action::navigate(format!("/apps/{}", app.id)));
            if installed(app) {
                r.trailing_text("Installed")
            } else {
                r
            }
        })
        .collect();
    Screen::push("store", "/")
        .title("Store")
        .refresh_on([key()])
        .refresh_on_appear()
        .body(vec![
            list(rows)
                .empty(empty_state("Nothing here yet").icon(Icon::Grid))
                .into(),
        ])
}

fn details(state: &AppState, app: &App, installed: bool, api: i32) -> Screen {
    let on_device = |action: &str| Action::call(action).param("id", app.id.clone());
    let on_server = |action: &str| Action::call(action).param("app", app.id.clone());
    let mut body = vec![
        vstack(vec![
            image(state.config.icon_url(&app.id), "").into(),
            text(&app.summary).tone(TextTone::Secondary).into(),
        ])
        .align(Align::Centre)
        .into(),
    ];
    if installed {
        body.push(
            button("Open", on_device("system.apps.open"))
                .primary()
                .into(),
        );
    } else if app.api > api {
        body.push(banner(Tone::Info, "This app needs a newer system.").into());
    } else {
        body.push(button("Get", on_server("store.install")).primary().into());
    }
    let uses: Vec<_> = app
        .permissions
        .iter()
        .filter_map(|p| package::permission_summary(p))
        .map(|summary| row(summary).into())
        .collect();
    if !uses.is_empty() {
        body.push(section("What it can do", uses).into());
    }
    let size = format!("{} KB", (app.size + 1023) / 1024);
    body.push(
        section(
            "About",
            vec![
                row("Version").trailing_text(app.version.to_string()).into(),
                row("Size").trailing_text(size).into(),
            ],
        )
        .into(),
    );
    if installed {
        body.push(
            button("Delete app", on_server("store.remove"))
                .destructive()
                .confirm(
                    confirm("Delete app?", "Delete", "Cancel")
                        .message("This also deletes everything the app has saved.")
                        .destructive(),
                )
                .into(),
        );
    }
    Screen::push("store.app", format!("/apps/{}", app.id))
        .title(&app.name)
        .refresh_on([key()])
        .body(body)
}

/// `POST /v1/device/ui/actions/{action_id}`. The server keeps the list; `then` has the device follow it at
/// once instead of at its next start.
pub async fn post_action(
    State(state): State<AppState>,
    Calling(device): Calling,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let caller = owner(&headers, &device)?;
    if !["store.install", "store.remove"].contains(&action.as_str()) {
        return Err(ApiError::NotFound);
    }
    if !caller.can(&bui_server::permissions::for_action(APP, &action)) {
        return Ok(no_store(ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let params = params(&body)?;
    let id = text_param(&params, "app")?;
    let then = |action: &str| Action::call(action).param("id", id);
    let result = if action == "store.install" {
        let app = apps::offer(&state.db, id).await?;
        match apps::install(&state, device.id, caller.user_id, &app).await? {
            Ok(()) => ActionResult::ok()
                .invalidate([key()])
                .then(then("system.apps.install")),
            Err(NotInstalled::TooMany) => {
                ActionResult::error("too_many_apps", "Delete an app first: this device is full.")
            }
        }
    } else {
        apps::uninstall(&state, device.id, id).await?;
        ActionResult::ok()
            .invalidate([key()])
            .then(then("system.apps.remove"))
    };
    bui_server::documents::check(result.validate(&policy(&state.config)), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(no_store(result))
}
