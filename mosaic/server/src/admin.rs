//! mosaic's section of the admin site (admin/docs/admin.md): every version of every app, and which one the store
//! offers (mosaic/docs/apps.md §8, ADR-0060). The screens need `mosaic.admin.view`, each action `mosaic.<action id>`.
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin` | Every app, and whether a newer version waits |
//! | `/admin/apps/<id>` | Its versions |
//! | `/admin/apps/<id>/<version>` | One version, with the button that publishes it |

use axum::{http::HeaderMap, response::Response};
use bui::{
    Action, ActionResult, DateStyle, Icon, Key, Params, Presentation, RowLeading, RowTrailing,
    Screen, TextTone, Tone, build::*,
};
use bui_server::{admin::Section, gateway::Caller};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    app::AppState,
    apps::{self, Kind, Overview, Version},
    error::ApiError,
    store_ui,
    ui::{APP, text_param},
};

pub const ACTIONS: [&str; 2] = ["admin.app.publish", "admin.app.withdraw"];

pub fn admin_section() -> Section {
    Section::new(APP, "mosaic")
        .icon(Icon::Grid)
        .entry("Apps", "/admin", Icon::Grid)
}

/// `GET /v1/admin`.
pub async fn get_section(headers: HeaderMap) -> Response {
    let caller = Caller::from_headers(&headers);
    bui_server::admin::respond(&admin_section(), caller.as_ref().map(|c| &c.permissions))
}

fn key() -> Key {
    Key("admin_apps".to_owned())
}

fn date(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(t.format(&Rfc3339).unwrap_or_default(), DateStyle::Relative)
}

/// `segments` are those after `/admin`.
pub async fn screen(
    state: &AppState,
    caller: &Caller,
    segments: &[&str],
) -> Result<Screen, ApiError> {
    if !caller.can(&bui_server::admin::view_permission(APP)) {
        return Err(ApiError::Forbidden);
    }
    if segments.is_empty() {
        return Ok(home(&apps::overview(&state.db).await?));
    }
    let ["apps", id, rest @ ..] = segments else {
        return Err(ApiError::NotFound);
    };
    let app = apps::overview(&state.db).await?;
    let app = app
        .into_iter()
        .find(|a| a.id == *id)
        .ok_or(ApiError::NotFound)?;
    let versions = apps::versions(&state.db, id).await?;
    match rest {
        [] => Ok(app_screen(&app, &versions)),
        [version] => versions
            .iter()
            .find(|v| v.about.version.to_string() == *version)
            .map(|v| version_screen(state, &app, v))
            .ok_or(ApiError::NotFound),
        _ => Err(ApiError::NotFound),
    }
}

fn offered(app: &Overview) -> String {
    match app.offered {
        Some(v) => format!("Version {v} in the store"),
        None => "Not in the store".to_owned(),
    }
}

fn home(all: &[Overview]) -> Screen {
    let rows = |system: bool| -> Vec<_> {
        all.iter()
            .filter(|a| a.system == system)
            .map(|a| {
                let r = row(&a.name)
                    .icon(Icon::Grid)
                    .subtitle(offered(a))
                    .action(Action::navigate(format!("/admin/apps/{}", a.id)));
                if a.offered.is_none_or(|v| v < a.newest) {
                    r.badge(badge(format!("Version {} waits", a.newest), Tone::Info))
                } else {
                    r
                }
            })
            .collect()
    };
    let nothing = empty_state("No apps yet")
        .icon(Icon::Grid)
        .message("A release uploads every new version. Publish it here.");
    let mut body = vec![section("Store", vec![list(rows(false)).empty(nothing).into()]).into()];
    let system = rows(true);
    if !system.is_empty() {
        let own = section("System", vec![list(system).into()])
            .footer("These come with the firmware. A newer version here replaces them.");
        body.push(own.into());
    }
    Screen::push("admin.apps", "/admin")
        .title("Apps")
        .refresh_on([key()])
        .refresh_on_appear()
        .body(body)
}

fn app_screen(app: &Overview, versions: &[Version]) -> Screen {
    let mut facts = vec![("Store".to_owned(), DisplayValue::text(offered(app)))];
    if let Some(t) = app.published_at {
        facts.push(("Published".to_owned(), date(t)));
    }
    if !app.system {
        facts.push(("Devices".to_owned(), DisplayValue::number(app.installs)));
    }
    let rows = versions
        .iter()
        .map(|v| {
            let number = v.about.version;
            let r = row(format!("Version {number}"))
                .subtitle(written_in(v.about.kind))
                .action(Action::navigate(format!("/admin/apps/{}/{number}", app.id)));
            if app.offered == Some(number) {
                r.trailing(RowTrailing::Badge {
                    text: "In the store".to_owned(),
                    tone: Tone::Positive,
                })
            } else {
                r.trailing_value(date(v.uploaded_at))
            }
        })
        .collect();
    let screen = Screen::push("admin.app", format!("/admin/apps/{}", app.id))
        .title(&app.name)
        .refresh_on([key()])
        .refresh_on_appear()
        .body(vec![
            key_value(facts).into(),
            section("Versions", vec![list(rows).into()]).into(),
        ]);
    if app.system || app.offered.is_none() {
        return screen;
    }
    let withdraw = Action::call("admin.app.withdraw").param("app", app.id.clone());
    let message = format!(
        "{} devices have it. They delete it, with everything it has saved.",
        app.installs
    );
    screen.footer(vec![
        button("Take out of the store", withdraw)
            .destructive()
            .confirm(
                confirm("Take it out of the store?", "Take out", "Cancel")
                    .message(message)
                    .destructive(),
            )
            .into(),
    ])
}

fn written_in(kind: Kind) -> &'static str {
    match kind {
        Kind::Json => "JSON",
        Kind::C => "C",
    }
}

fn version_screen(state: &AppState, app: &Overview, v: &Version) -> Screen {
    let a = &v.about;
    let mut facts = vec![
        ("Written in", DisplayValue::text(written_in(a.kind))),
        ("Needs API", DisplayValue::number(a.api.into())),
        ("Uploaded", date(v.uploaded_at)),
    ];
    if !v.source.is_empty() {
        let short: String = v.source.chars().take(12).collect();
        facts.push(("Built from", DisplayValue::text(short)));
    }
    let facts = facts.into_iter().map(|(k, v)| (k.to_owned(), v));
    let mut body = vec![
        text(&a.summary).tone(TextTone::Secondary).into(),
        key_value(facts).into(),
    ];
    body.extend(store_ui::about(a));
    let mut screen = Screen::push(
        "admin.app.version",
        format!("/admin/apps/{}/{}", a.id, a.version),
    )
    .title(format!("{} {}", a.name, a.version))
    .refresh_on([key()]);
    if app.offered == Some(a.version) {
        // The bucket has the picture of the version that is offered, and no other
        let picture = row("In the store").leading(RowLeading::Image {
            url: state.config.icon_url(&a.id),
            alt: String::new(),
            large: false,
        });
        body.insert(0, picture.into());
    } else {
        let publish = Action::call("admin.app.publish")
            .param("app", a.id.clone())
            .param("version", i64::from(a.version));
        let older = app.offered.is_some_and(|v| v > a.version);
        let message = match (older, app.system) {
            (true, true) => "Devices with a newer version keep it.",
            (true, false) => "Devices go back to it when they next look for updates.",
            _ => "Devices get it when they next look for updates.",
        };
        let ask = confirm(
            format!("Publish version {}?", a.version),
            "Publish",
            "Cancel",
        )
        .message(message);
        screen = screen.footer(vec![
            button("Publish", publish).primary().confirm(ask).into(),
        ]);
    }
    screen.body(body)
}

pub async fn run(
    state: &AppState,
    caller: &Caller,
    action: &str,
    p: &Params,
) -> Result<ActionResult, ApiError> {
    let app = text_param(p, "app")?;
    let message = if action == "admin.app.publish" {
        let version = match p.get("version") {
            Some(bui::FormValue::Integer(v)) => i32::try_from(*v).ok(),
            _ => None,
        }
        .ok_or_else(|| ApiError::InvalidRequest("version must be a whole number".into()))?;
        apps::publish(state, app, version, Some(caller.user_id)).await?;
        format!("Version {version} is in the store")
    } else {
        apps::withdraw(state, app).await?;
        "Out of the store".to_owned()
    };
    Ok(ActionResult::ok()
        .invalidate([key()])
        .toast(message, Tone::Positive)
        .then(Action::navigate_as(
            format!("/admin/apps/{app}"),
            Presentation::Replace,
        )))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
