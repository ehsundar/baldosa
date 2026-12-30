//! The inbox (messaging/docs/messaging.md §8): one list of a person's messages, shown inside every app through
//! a gateway mount, with the host app's permissions (`<app>.inbox.*`, as the gateway filters them per
//! app). Items from every app appear in every app's inbox, each labelled with its app.
//!
//! | Request (as messaging gets it) | Host route | Shows / does |
//! |---|---|---|
//! | `GET /v1/mounts/{app}/ui/screens/inbox[?page=N]` | `/inbox` | The person's items, newest first; unread ones badged; "Before you joined" for items planned before the first sign-in |
//! | `GET /v1/mounts/{app}/ui/screens/inbox/{id}` | `/inbox/{id}` | One item: title, body, its link as a button; opening it marks it read |
//! | `POST /v1/mounts/{app}/ui/actions/inbox.*` | | The actions below |
//! | `GET /v1/mounts/{app}/ui/screens/inbox/preferences` | `/inbox/preferences` (sheet) | Per category (service, marketing) and channel that is on: toggles |
//! | `GET /v1/mounts/{app}/inbox/unread` | | `{"unread": n}` for the shell's bell, with an `ETag` |
//!
//! | Action | Params | Permission | Does |
//! |---|---|---|---|
//! | `inbox.read` · `inbox.unread` | `id` | `<app>.inbox.read` | Marks the item |
//! | `inbox.archive` | `id` | `<app>.inbox.archive` | Hides it from the list |
//! | `inbox.archive_all` | | `<app>.inbox.archive` | Hides every item |
//! | `inbox.preferences.save` | `<category>.<channel>` toggles | `<app>.inbox.preferences` | Records the person's choices (`source = 'settings'`) |

use std::collections::BTreeMap;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bui::{
    Action, ActionResult, Component, DisplayValue, FormValue, Icon, Key, Params, Presentation,
    Screen, Tone, build::*, ui,
};
use serde_json::json;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::AppState,
    auth::MaybeViewer,
    config::is_word,
    error::{ActionError, ApiError},
    templates::{Category, Channel},
    ui::{Ctx, Scope, action_json, params, policy, run_idempotent},
};

pub const ACTIONS: [&str; 5] = [
    "inbox.read",
    "inbox.unread",
    "inbox.archive",
    "inbox.archive_all",
    "inbox.preferences.save",
];

/// The categories a person chooses for (transactional messages always go; invitations only reach
/// people who never signed in, so there is nothing to choose once they have).
pub const CHOSEN: [Category; 2] = [Category::Service, Category::Marketing];

/// Refetched when the person's preferences change.
pub fn preferences_key() -> Key {
    Key("inbox:preferences".to_owned())
}

/// Refetched when the person's inbox changes.
pub fn key() -> Key {
    Key("inbox".to_owned())
}

/// Refetched when one item changes.
pub fn item_key(id: Uuid) -> Key {
    Key(format!("inbox:{id}"))
}

/// The host app's permission for an action: `<app>.inbox.read` or `<app>.inbox.archive`.
pub fn permission(app: &str, action_id: &str) -> String {
    let verb = if action_id.starts_with("inbox.archive") {
        "archive"
    } else if action_id.starts_with("inbox.preferences") {
        "preferences"
    } else {
        "read"
    };
    format!("{app}.inbox.{verb}")
}

/// The host app's id from the mount path (a word, as app ids are).
pub fn host(app: &str) -> Result<&str, ApiError> {
    if is_word(app) {
        Ok(app)
    } else {
        Err(ApiError::NotFound)
    }
}

fn when(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(
        t.format(&Rfc3339).unwrap_or_default(),
        bui::DateStyle::Relative,
    )
}

/// What an app is called where people read it; its code name is not that (ADR-0038).
fn app_label(app: &str) -> &str {
    match app {
        "platform" => "baldosa.app",
        "tiles" => "Baldosa",
        "todos" => "Tasks",
        "store" => "Store",
        other => other,
    }
}

async fn inbox_list(
    ctx: &Ctx,
    user: Uuid,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.messaging.inbox_page_size;
    let page: i64 = match query.get("page") {
        None => 1,
        Some(p) => p
            .parse()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or(ApiError::NotFound)?,
    };
    let items = sqlx::query!(
        "SELECT id, app, title, created_at, read_at, before_sign_in FROM inbox_items
          WHERE user_id = $1 AND archived_at IS NULL
          ORDER BY created_at DESC, id DESC
          LIMIT $2 OFFSET $3",
        user,
        size + 1,
        (page - 1).saturating_mul(size),
    )
    .fetch_all(ctx.db())
    .await?;
    let more = items.len() > usize::try_from(size).unwrap_or(usize::MAX);
    let (mut joined, mut before) = (Vec::new(), Vec::new());
    for i in items.into_iter().take(usize::try_from(size).unwrap_or(0)) {
        let mut r = row(i.title)
            .subtitle(app_label(&i.app))
            .trailing_value(when(i.created_at))
            .action(Action::navigate(format!("/inbox/{}", i.id)));
        if i.read_at.is_none() {
            r = r.badge(badge("New", Tone::Info));
        }
        if i.before_sign_in {
            before.push(r);
        } else {
            joined.push(r);
        }
    }
    let empty = joined.is_empty() && before.is_empty() && page == 1;
    let mut body: Vec<Component> = Vec::new();
    if empty {
        body.push(empty_state("Nothing here yet").icon(Icon::Inbox).into());
    } else {
        let mut l = list(joined).id("inbox");
        if more {
            l = l.next(format!("/inbox?page={}", page + 1), 3);
        }
        body.push(l.into());
        if !before.is_empty() {
            body.push(section("Before you joined", ui![list(before)]).into());
        }
    }
    let mut toolbar: Vec<Component> = ui![icon_button(
        Icon::Settings,
        "Message preferences",
        Action::navigate_as("/inbox/preferences", Presentation::Sheet)
    )];
    if !empty {
        toolbar.push(
            icon_button(
                Icon::Archive,
                "Archive all",
                Action::call("inbox.archive_all"),
            )
            .confirm(
                confirm("Archive every message?", "Archive all", "Keep")
                    .message("They leave your inbox; nothing is deleted."),
            )
            .into(),
        );
    }
    Ok(Screen::push("inbox", "/inbox")
        .title("Inbox")
        .refresh_on([key()])
        .body(body)
        .toolbar(toolbar))
}

async fn item(ctx: &Ctx, user: Uuid, id: Uuid) -> Result<Screen, ApiError> {
    // Opening an item marks it read (harmless to repeat).
    let i = sqlx::query!(
        "UPDATE inbox_items SET read_at = coalesce(read_at, now())
          WHERE id = $1 AND user_id = $2
          RETURNING app, title, body, link, created_at, archived_at",
        id,
        user
    )
    .fetch_optional(ctx.db())
    .await?
    .ok_or(ApiError::NotFound)?;
    let mut body: Vec<Component> = vec![
        caption(format!(
            "{} · {}",
            app_label(&i.app),
            i.created_at.format(&Rfc3339).unwrap_or_default()
        ))
        .into(),
    ];
    body.extend(serde_json::from_value::<Vec<Component>>(i.body).unwrap_or_default());
    let mut buttons: Vec<Component> = Vec::new();
    if let Some(link) = i.link {
        let own = link.starts_with(&format!("{}/", ctx.config().public_origin));
        let open = if own {
            Action::open_url_trusted(link)
        } else {
            Action::open_url(link)
        };
        buttons.push(button("Open", open).primary().into());
    }
    buttons.push(
        button(
            "Mark as unread",
            Action::call("inbox.unread").param("id", id.to_string()),
        )
        .into(),
    );
    if i.archived_at.is_none() {
        buttons.push(
            button(
                "Archive",
                Action::call("inbox.archive").param("id", id.to_string()),
            )
            .icon(Icon::Archive)
            .into(),
        );
    }
    body.push(section("", buttons).into());
    Ok(Screen::push("inbox_item", format!("/inbox/{id}"))
        .title(i.title)
        .refresh_on([key(), item_key(id)])
        .body(body))
}

/// What people call a category on the preferences screen.
fn category_label(c: Category) -> (&'static str, &'static str) {
    match c {
        Category::Service => (
            "News about the service",
            "New features, changes to the terms, planned downtime.",
        ),
        Category::Marketing => ("Offers and newsletters", "Only if you want them."),
        Category::Invitation => ("Invitations", ""),
        Category::Transactional => ("About what you do", ""),
    }
}

/// The channels that are on, as people know them.
fn channels_on(config: &crate::config::Config) -> Vec<Channel> {
    Channel::EXTERNAL
        .into_iter()
        .filter(|c| config.channel(c.as_str()).is_some())
        .collect()
}

fn channel_label(c: Channel) -> &'static str {
    match c {
        Channel::Email => "Email",
        Channel::Device => "On your mosaic devices",
        Channel::Inbox => "Inbox",
    }
}

async fn preferences(ctx: &Ctx, user: Uuid) -> Result<Screen, ApiError> {
    let chosen: BTreeMap<(String, String), bool> = sqlx::query!(
        "SELECT category, channel, enabled FROM preferences WHERE user_id = $1",
        user
    )
    .fetch_all(ctx.db())
    .await?
    .into_iter()
    .map(|r| ((r.category, r.channel), r.enabled))
    .collect();
    let channels = channels_on(ctx.config());
    let mut fields: Vec<Component> = vec![
        text(
            "Messages about what you do, such as receipts, always reach you. Everything still \
              appears in your inbox; these choose what is also sent elsewhere.",
        )
        .into(),
    ];
    if channels.is_empty() {
        fields.push(
            empty_state("Nothing is sent outside your inbox yet")
                .icon(Icon::Inbox)
                .into(),
        );
    } else {
        for c in CHOSEN {
            let (title, hint) = category_label(c);
            let toggles: Vec<Component> = channels
                .iter()
                .map(|ch| {
                    let on = chosen
                        .get(&(c.as_str().to_owned(), ch.as_str().to_owned()))
                        .copied()
                        .unwrap_or_else(|| ctx.config().consent_default(c.as_str(), ch.as_str()));
                    toggle(
                        format!("{}.{}", c.as_str(), ch.as_str()),
                        channel_label(*ch),
                        on,
                    )
                    .into()
                })
                .collect();
            let mut children: Vec<Component> = Vec::new();
            if !hint.is_empty() {
                children.push(caption(hint).into());
            }
            children.extend(toggles);
            fields.push(section(title, children).into());
        }
        fields.push(caption("Emails go to your account's address.").into());
        fields.push(
            button("Save", Action::submit("inbox.preferences.save"))
                .primary()
                .into(),
        );
    }
    Ok(Screen::sheet("inbox_preferences", "/inbox/preferences")
        .title("Message preferences")
        .refresh_on([preferences_key()])
        .body(ui![
            form("preferences", fields).on_submit(Action::submit("inbox.preferences.save"))
        ]))
}

/// `/inbox/emails`: what is sent by email, each switch saved as it is moved.
async fn emails(ctx: &Ctx, user: Uuid) -> Result<Screen, ApiError> {
    let email = Channel::Email.as_str();
    let chosen: BTreeMap<String, bool> = sqlx::query!(
        "SELECT category, enabled FROM preferences WHERE user_id = $1 AND channel = $2",
        user,
        email
    )
    .fetch_all(ctx.db())
    .await?
    .into_iter()
    .map(|r| (r.category, r.enabled))
    .collect();
    let switch = |c: Category, label: &str, help: &str| -> Component {
        let on = chosen
            .get(c.as_str())
            .copied()
            .unwrap_or_else(|| ctx.config().consent_default(c.as_str(), email));
        toggle(format!("{}.{email}", c.as_str()), label, on)
            .help(help)
            .on_change(Action::submit("inbox.preferences.save").param(AT_ONCE, true))
            .into()
    };
    Ok(Screen::push("inbox_emails", "/inbox/emails")
        .title("Emails")
        .refresh_on([preferences_key()])
        .body(ui![
            form(
                "emails",
                vec![
                    switch(
                        Category::Service,
                        "A tile is about to come down",
                        "One email, the day before"
                    ),
                    switch(
                        Category::Marketing,
                        "News about the wall",
                        "A few times a year"
                    ),
                ]
            ),
            text(
                "We always email you when you ask us something, or when a picture is taken off the wall."
            )
            .tone(bui::TextTone::Secondary),
        ]))
}

/// Sent by a switch that saves as it is moved: the screen stays and says nothing.
const AT_ONCE: &str = "at_once";

/// Records the person's choices from the preferences form.
async fn save_preferences(ctx: &Ctx, user: Uuid, p: &Params) -> Result<ActionResult, ActionError> {
    let mut tx = ctx.db().begin().await?;
    for c in CHOSEN {
        for ch in channels_on(ctx.config()) {
            let Some(FormValue::Bool(on)) = p.get(&format!("{}.{}", c.as_str(), ch.as_str()))
            else {
                continue;
            };
            sqlx::query!(
                "INSERT INTO preferences (user_id, category, channel, enabled, source)
                 VALUES ($1, $2, $3, $4, 'settings')
                 ON CONFLICT (user_id, category, channel)
                 DO UPDATE SET enabled = $4, source = 'settings', updated_at = now()
                 WHERE preferences.enabled <> $4",
                user,
                c.as_str(),
                ch.as_str(),
                on
            )
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    if p.contains_key(AT_ONCE) {
        return Ok(ActionResult::ok().invalidate([preferences_key()]));
    }
    Ok(ActionResult::ok()
        .toast("Preferences saved.", Tone::Positive)
        .invalidate([preferences_key()])
        .then(Action::dismiss()))
}

/// The screen at an inbox `route` for the signed-in person.
async fn build(
    ctx: &Ctx,
    app: &str,
    route: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let viewer = ctx.require(&permission(app, "inbox.read"))?;
    let user = viewer.user_id;
    let segments: Vec<&str> = route.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["inbox"] => inbox_list(ctx, user, query).await,
        ["inbox", "preferences"] => {
            ctx.require(&permission(app, "inbox.preferences.save"))?;
            preferences(ctx, user).await
        }
        ["inbox", "emails"] => {
            ctx.require(&permission(app, "inbox.preferences.save"))?;
            emails(ctx, user).await
        }
        ["inbox", id] => item(ctx, user, id.parse().map_err(|_| ApiError::NotFound)?).await,
        _ => Err(ApiError::NotFound),
    }
}

async fn screen(
    state: AppState,
    viewer: MaybeViewer,
    app: &str,
    route: &str,
    query: &BTreeMap<String, String>,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let caps = bui_server::http::capabilities(headers)?;
    let app = host(app)?;
    let ctx = Ctx {
        state,
        viewer: viewer.0,
    };
    let screen = build(&ctx, app, route, query).await?.for_client(&caps);
    bui_server::documents::check(screen.validate(&policy(ctx.config())), "screen", &screen.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(bui_server::http::screen_json(headers, &screen)?)
}

/// `GET /v1/mounts/{app}/ui/screens/inbox`.
pub async fn get_list(
    State(state): State<AppState>,
    viewer: MaybeViewer,
    Path(app): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    screen(state, viewer, &app, "/inbox", &query, &headers).await
}

/// `GET /v1/mounts/{app}/ui/screens/inbox/{*rest}`.
pub async fn get_screen(
    State(state): State<AppState>,
    viewer: MaybeViewer,
    Path((app, rest)): Path<(String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let route = format!("/inbox/{}", rest.trim_matches('/'));
    screen(state, viewer, &app, &route, &query, &headers).await
}

/// `GET /v1/mounts/{app}/inbox/unread`: `{"unread": n, "poll_secs": s}`, cheap, with a weak `ETag` of the
/// count; `poll_secs` (`limits.messaging.inbox_poll_secs`) tells the shell's bell how often to ask.
pub async fn get_unread(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path(app): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let app = host(&app)?;
    let ctx = Ctx { state, viewer };
    let user = ctx.require(&permission(app, "inbox.read"))?.user_id;
    let n = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM inbox_items
            WHERE user_id = $1 AND read_at IS NULL AND archived_at IS NULL"#,
        user
    )
    .fetch_one(ctx.db())
    .await?;
    let etag = format!("W/\"unread-{n}\"");
    let cache = [
        (
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-cache"),
        ),
        (
            header::ETAG,
            HeaderValue::from_str(&etag).map_err(|e| ApiError::Internal(e.into()))?,
        ),
    ];
    let matches = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
    if matches {
        return Ok((StatusCode::NOT_MODIFIED, cache).into_response());
    }
    let poll_secs = ctx.config().limits.messaging.inbox_poll_secs;
    Ok((
        cache,
        axum::Json(json!({ "unread": n, "poll_secs": poll_secs })),
    )
        .into_response())
}

fn id_param(p: &Params) -> Result<Uuid, ActionError> {
    match p.get("id") {
        Some(FormValue::Text(s)) => s.parse().map_err(|_| ApiError::NotFound.into()),
        _ => Err(ApiError::NotFound.into()),
    }
}

/// Runs an inbox action for the signed-in person (its permission was checked).
pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    if action_id == "inbox.preferences.save" {
        return save_preferences(ctx, user, &p).await;
    }
    if action_id == "inbox.archive_all" {
        let n = sqlx::query!(
            "UPDATE inbox_items SET archived_at = now(), read_at = coalesce(read_at, now())
              WHERE user_id = $1 AND archived_at IS NULL",
            user
        )
        .execute(ctx.db())
        .await?
        .rows_affected();
        return Ok(ActionResult::ok()
            .toast(
                match n {
                    0 => "Nothing to archive.".to_owned(),
                    1 => "1 message archived.".to_owned(),
                    n => format!("{n} messages archived."),
                },
                Tone::Positive,
            )
            .invalidate([key()]));
    }
    let id = id_param(&p)?;
    let db = ctx.db();
    let done = match action_id {
        "inbox.read" => sqlx::query!(
            "UPDATE inbox_items SET read_at = coalesce(read_at, now()) WHERE id = $1 AND user_id = $2",
            id,
            user
        )
        .execute(db)
        .await?
        .rows_affected(),
        "inbox.unread" => sqlx::query!(
            "UPDATE inbox_items SET read_at = NULL WHERE id = $1 AND user_id = $2",
            id,
            user
        )
        .execute(db)
        .await?
        .rows_affected(),
        "inbox.archive" => sqlx::query!(
            "UPDATE inbox_items SET archived_at = coalesce(archived_at, now()),
                    read_at = coalesce(read_at, now())
              WHERE id = $1 AND user_id = $2",
            id,
            user
        )
        .execute(db)
        .await?
        .rows_affected(),
        _ => return Err(ApiError::NotFound.into()),
    };
    if done == 0 {
        return Err(ApiError::NotFound.into());
    }
    let result = ActionResult::ok().invalidate([key(), item_key(id)]);
    Ok(match action_id {
        "inbox.archive" => result
            .toast("Archived.", Tone::Positive)
            .then(Action::dismiss()),
        "inbox.unread" => result.then(Action::dismiss()),
        _ => result,
    })
}

/// `POST /v1/mounts/{app}/ui/actions/{action_id}`.
pub async fn post_action(
    State(state): State<AppState>,
    MaybeViewer(viewer): MaybeViewer,
    Path((app, action_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    if action_id == crate::contact::ACTION {
        let app = host(&app)?;
        return crate::contact::send(state, viewer, app, &headers, &body).await;
    }
    if !ACTIONS.contains(&action_id.as_str()) {
        return Err(ApiError::NotFound);
    }
    let app = host(&app)?.to_owned();
    let ctx = Ctx { state, viewer };
    let viewer = ctx.signed_in()?;
    if !viewer.can(&permission(&app, &action_id)) {
        return Ok(action_json(&ActionResult::error(
            "forbidden",
            "You don't have permission to do this.",
        )));
    }
    let user = viewer.user_id;
    let params = params(&body)?;
    let key = bui_server::http::idempotency_key(
        &headers,
        ctx.config().limits.api.idempotency_key_max_bytes,
    )?;
    let recorded = format!("{app}:{action_id}");
    let result =
        run_idempotent(&ctx, user, Scope::Inbox, &recorded, key.as_deref(), params).await?;
    bui_server::documents::check(result.validate(&policy(ctx.config())), "action result", "")
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(action_json(&result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_shown_under_their_product_names() {
        assert_eq!(app_label("tiles"), "Baldosa");
        assert_eq!(app_label("todos"), "Tasks");
        assert_eq!(app_label("mosaic"), "mosaic");
    }
}
