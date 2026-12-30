//! The admin's Messages and Outbox screens (messaging/docs/messaging.md §11).
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/messages?template&user&status&app&campaign&page` | Messages, newest first, filtered |
//! | `/admin/messages/{id}` | Parameters, copy revision, the inbox item, each dispatch |
//! | `/admin/outbox[?page]` | What the `dev` connector kept, newest first |
//! | `/admin/outbox/{dispatch}` | One kept email: subject, preheader, the plain text, a link to its HTML |
//!
//! The HTML itself is `GET /v1/admin/outbox/{dispatch}/html` ([`outbox_html`]), opened by the browser from a
//! short-lived signed link (ADR-0042: a page load carries no sign-in).

use std::collections::BTreeMap;

use axum::{
    extract::{Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
};
use bui::{Action, Component, DisplayValue, Icon, Screen, Tone, build::*, ui};
use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    app::AppState,
    connectors::Content,
    error::ApiError,
    ui::Ctx,
    unsubscribe::{same, signature},
};

fn when(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(
        t.format(&Rfc3339).unwrap_or_default(),
        bui::DateStyle::Relative,
    )
}

fn status_badge(status: &str) -> bui::Badge {
    let tone = match status {
        "planned" | "sent" | "delivered" => Tone::Positive,
        "skipped" => Tone::Neutral,
        "failed" | "bounced" | "complained" => Tone::Danger,
        _ => Tone::Warning,
    };
    badge(status.to_owned(), tone)
}

fn page_of(query: &BTreeMap<String, String>) -> Result<i64, ApiError> {
    match query.get("page") {
        None => Ok(1),
        Some(p) => p.parse().ok().filter(|p| *p >= 1).ok_or(ApiError::NotFound),
    }
}

pub async fn messages_list(
    ctx: &Ctx,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.admin.page_size;
    let page = page_of(query)?;
    let filter = |k: &str| query.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let user = match filter("user") {
        Some(u) => Some(u.parse::<Uuid>().map_err(|_| ApiError::NotFound)?),
        None => None,
    };
    let campaign = match filter("campaign") {
        Some(c) => Some(c.parse::<Uuid>().map_err(|_| ApiError::NotFound)?),
        None => None,
    };
    let rows = sqlx::query!(
        r#"SELECT m.id, m.template, m.user_id, m.app, m.status, m.skip_reason, m.requested_at,
                  (SELECT string_agg(d.channel || ' ' || d.status, ', ' ORDER BY d.channel)
                     FROM dispatches d WHERE d.message_id = m.id) AS channels
             FROM messages m
            WHERE ($1::text IS NULL OR m.template = $1)
              AND ($2::uuid IS NULL OR m.user_id = $2)
              AND ($3::text IS NULL OR m.status = $3)
              AND ($4::text IS NULL OR m.app = $4)
              AND ($7::uuid IS NULL OR m.campaign_id = $7)
            ORDER BY m.requested_at DESC, m.id DESC
            LIMIT $5 OFFSET $6"#,
        filter("template"),
        user,
        filter("status"),
        filter("app"),
        size + 1,
        (page - 1).saturating_mul(size),
        campaign,
    )
    .fetch_all(ctx.db())
    .await?;
    let more = rows.len() > usize::try_from(size).unwrap_or(usize::MAX);
    let items: Vec<bui::Row> = rows
        .iter()
        .take(usize::try_from(size).unwrap_or(0))
        .map(|m| {
            let detail = m
                .skip_reason
                .clone()
                .or_else(|| m.channels.clone())
                .unwrap_or_else(|| "inbox".into());
            row(m.template.clone())
                .subtitle(format!("{} · {} · {detail}", m.user_id, m.app))
                .badge(status_badge(&m.status))
                .trailing_value(when(m.requested_at))
                .action(Action::navigate(format!("/admin/messages/{}", m.id)))
        })
        .collect();
    let route_query: Vec<String> = ["template", "user", "status", "app", "campaign"]
        .iter()
        .filter_map(|k| filter(k).map(|v| format!("{k}={v}")))
        .collect();
    let base = if route_query.is_empty() {
        "/admin/messages".to_owned()
    } else {
        format!("/admin/messages?{}", route_query.join("&"))
    };
    let sep = if route_query.is_empty() { '?' } else { '&' };
    let mut l = list(items)
        .id("messages")
        .empty(empty_state("No messages").icon(Icon::Mail));
    if more {
        l = l.next(format!("{base}{sep}page={}", page + 1), 3);
    }
    let filters = form(
        "filter",
        ui![
            text_field("template", "Template").value(filter("template").unwrap_or_default()),
            text_field("user", "User id").value(filter("user").unwrap_or_default()),
            text_field("status", "Status (requested, planned, skipped)")
                .value(filter("status").unwrap_or_default()),
            text_field("app", "App").value(filter("app").unwrap_or_default()),
            hidden("campaign", filter("campaign").unwrap_or_default()),
            button("Search", Action::submit("admin.messages.search"))
        ],
    );
    Ok(Screen::push("messaging_admin_messages", base)
        .title("Messages")
        .refresh_on([super::key()])
        .body(ui![section("Search", ui![filters]), l]))
}

pub async fn detail(ctx: &Ctx, id: &str) -> Result<Screen, ApiError> {
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let m = sqlx::query!(
        r#"SELECT template, user_id, app, idempotency_key, params, category, inviter, copy_document,
                copy_rev, correlation_id, status, skip_reason, requested_at, send_at, planned_at,
                address IS NOT NULL AS "to_address!"
           FROM messages WHERE id = $1"#,
        id
    )
    .fetch_optional(ctx.db())
    .await?
    .ok_or(ApiError::NotFound)?;
    let mut body: Vec<Component> = Vec::new();
    if let Some(r) = &m.skip_reason {
        body.push(banner(Tone::Neutral, r.clone()).title("Skipped").into());
    } else if m.status == "requested" {
        body.push(
            banner(
                Tone::Warning,
                "Not planned yet: waiting for send_at, identity or valid copy (see the bus).",
            )
            .into(),
        );
    }
    let mut facts = vec![
        (
            "Template".to_owned(),
            DisplayValue::text(m.template.clone()),
        ),
        (
            "Person".to_owned(),
            DisplayValue::text(m.user_id.to_string()),
        ),
        ("Asked by".to_owned(), DisplayValue::text(m.app.clone())),
        (
            "Category".to_owned(),
            DisplayValue::text(m.category.clone()),
        ),
        ("Status".to_owned(), DisplayValue::text(m.status.clone())),
        ("Requested".to_owned(), when(m.requested_at)),
        (
            "Idempotency key".to_owned(),
            DisplayValue::text(m.idempotency_key.clone()),
        ),
    ];
    if let Some(at) = m.send_at {
        facts.push(("Not before".to_owned(), when(at)));
    }
    if let Some(at) = m.planned_at {
        facts.push(("Planned".to_owned(), when(at)));
    }
    if let Some(c) = m.correlation_id {
        facts.push(("Correlation".to_owned(), DisplayValue::text(c.to_string())));
    }
    body.push(key_value(facts).into());
    // What goes to an address may be a way in (a sign-in code), and is forgotten once it is sent.
    let params: Vec<bui::Row> = match &m.params {
        _ if m.to_address => {
            vec![row("Not shown").subtitle("It goes to an address, not to a person")]
        }
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| {
                row(k.clone()).subtitle(match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    body.push(section("Parameters", ui![list(params).empty(empty_state("None"))]).into());
    if let (Some(doc), Some(rev)) = (m.copy_document, m.copy_rev) {
        body.push(
            section(
                "Copy",
                ui![row(format!("Version {rev}"))
                    .icon(Icon::Edit)
                    .action(Action::navigate(format!(
                        "/admin/templates/{}/copies/{doc}/{rev}",
                        m.template
                    )))],
            )
            .into(),
        );
    }
    let item = sqlx::query!(
        "SELECT title, body, link, read_at, archived_at, before_sign_in FROM inbox_items
          WHERE message_id = $1",
        id
    )
    .fetch_optional(ctx.db())
    .await?;
    if let Some(i) = item {
        let mut card_body: Vec<Component> = vec![title(i.title).into()];
        card_body.extend(serde_json::from_value::<Vec<Component>>(i.body).unwrap_or_default());
        if let Some(l) = i.link {
            card_body.push(caption(format!("Opens {l}")).into());
        }
        let state = match (i.read_at, i.archived_at) {
            (_, Some(_)) => "archived",
            (Some(_), None) => "read",
            (None, None) => "unread",
        };
        body.push(
            section(
                format!(
                    "Inbox ({state}{})",
                    if i.before_sign_in {
                        ", before first sign-in"
                    } else {
                        ""
                    }
                ),
                vec![card(card_body).into()],
            )
            .into(),
        );
    }
    let dispatches = sqlx::query!(
        r#"SELECT id, channel, connector, status, reason, address_masked, provider_id, attempts,
                  queued_at, sent_at,
                  CASE WHEN channel = 'device' THEN content END AS notification,
                  EXISTS (SELECT 1 FROM dev_outbox o WHERE o.dispatch_id = dispatches.id) AS "kept!"
             FROM dispatches WHERE message_id = $1 ORDER BY channel"#,
        id
    )
    .fetch_all(ctx.db())
    .await?;
    let notifications: Vec<Component> = dispatches
        .iter()
        .filter_map(|d| serde_json::from_value(d.notification.clone()?).ok())
        .filter_map(|c| match c {
            Content::Device(n) => Some(super::templates::device_section(&n)),
            Content::Email(_) => None,
        })
        .collect();
    let rows: Vec<bui::Row> = dispatches
        .into_iter()
        .map(|d| {
            let mut sub = vec![d.address_masked.unwrap_or_default()];
            if let Some(c) = d.connector {
                sub.push(format!("via {c}"));
            }
            if let Some(r) = d.reason {
                sub.push(r);
            }
            if let Some(p) = d.provider_id {
                sub.push(p);
            }
            sub.push(format!("{} attempt(s)", d.attempts));
            let mut r = row(d.channel)
                .subtitle(sub.join(" · "))
                .badge(status_badge(&d.status))
                .trailing_value(when(d.sent_at.unwrap_or(d.queued_at)));
            if d.kept {
                r = r.action(Action::navigate(format!("/admin/outbox/{}", d.id)));
            }
            r
        })
        .collect();
    body.push(section("Channels", ui![list(rows).empty(empty_state("Inbox only"))]).into());
    body.extend(notifications);
    Ok(
        Screen::push("messaging_admin_message", format!("/admin/messages/{id}"))
            .title(m.template)
            .refresh_on([super::key()])
            .body(body),
    )
}

pub async fn outbox(ctx: &Ctx, query: &BTreeMap<String, String>) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.admin.page_size;
    let page = page_of(query)?;
    let rows = sqlx::query!(
        r#"SELECT o.dispatch_id, o.channel, o.connector, o.address_masked, o.created_at,
                  coalesce(o.content->>'subject', o.content->>'title') AS subject, m.template
             FROM dev_outbox o JOIN dispatches d ON d.id = o.dispatch_id
             JOIN messages m ON m.id = d.message_id
            ORDER BY o.created_at DESC, o.dispatch_id DESC
            LIMIT $1 OFFSET $2"#,
        size + 1,
        (page - 1).saturating_mul(size),
    )
    .fetch_all(ctx.db())
    .await?;
    let more = rows.len() > usize::try_from(size).unwrap_or(usize::MAX);
    let items: Vec<bui::Row> = rows
        .into_iter()
        .take(usize::try_from(size).unwrap_or(0))
        .map(|o| {
            row(o.subject.unwrap_or_else(|| o.template.clone()))
                .subtitle(format!(
                    "{} · {} · {} via {}",
                    o.template, o.address_masked, o.channel, o.connector
                ))
                .icon(Icon::Mail)
                .trailing_value(when(o.created_at))
                .action(Action::navigate(format!("/admin/outbox/{}", o.dispatch_id)))
        })
        .collect();
    let mut l = list(items)
        .id("outbox")
        .empty(empty_state("Nothing sent through the dev connector").icon(Icon::Inbox));
    if more {
        l = l.next(format!("/admin/outbox?page={}", page + 1), 3);
    }
    let mut body: Vec<Component> = Vec::new();
    if ctx.config().production() {
        body.push(
            banner(
                Tone::Warning,
                "The dev connector sends nothing: these were never delivered.",
            )
            .into(),
        );
    }
    body.push(l.into());
    Ok(Screen::push("messaging_admin_outbox", "/admin/outbox")
        .title("Outbox")
        .refresh_on([super::key()])
        .body(body))
}

async fn kept(db: &sqlx::PgPool, dispatch: Uuid) -> Result<(Content, String, Uuid), ApiError> {
    let o = sqlx::query!(
        "SELECT o.content, o.address_masked, d.message_id
           FROM dev_outbox o JOIN dispatches d ON d.id = o.dispatch_id
          WHERE o.dispatch_id = $1",
        dispatch
    )
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::NotFound)?;
    let content: Content =
        serde_json::from_value(o.content).map_err(|e| ApiError::Internal(e.into()))?;
    Ok((content, o.address_masked, o.message_id))
}

pub async fn outbox_item(ctx: &Ctx, dispatch: &str) -> Result<Screen, ApiError> {
    let dispatch: Uuid = dispatch.parse().map_err(|_| ApiError::NotFound)?;
    let (content, address, message) = kept(ctx.db(), dispatch).await?;
    let e = match content {
        Content::Email(e) => e,
        Content::Device(n) => {
            let body = ui![
                key_value([("To".to_owned(), DisplayValue::text(address))]),
                super::templates::device_section(&n),
                message_button(message)
            ];
            return Ok(outbox_screen(dispatch, body));
        }
    };
    let mut links = Vec::new();
    // Signed with the secret of the unsubscribe links; without one there is no link.
    let expires =
        OffsetDateTime::now_utc().unix_timestamp() + ctx.config().limits.messaging.outbox_link_secs;
    if let Some(sig) = ctx
        .config()
        .unsubscribe_secret()
        .and_then(|s| signature(s, &html_link(dispatch, expires)))
    {
        let html = format!(
            "{}/messaging/api/v1/admin/outbox/{dispatch}/html?expires={expires}&sig={sig}",
            ctx.config().public_origin
        );
        links.push(Component::from(
            button("Open the HTML", Action::open_url_trusted(html)).icon(Icon::External),
        ));
    }
    links.push(message_button(message));
    let body = ui![
        key_value([
            ("To".to_owned(), DisplayValue::text(address)),
            ("Subject".to_owned(), DisplayValue::text(e.subject)),
            ("Preheader".to_owned(), DisplayValue::text(e.preheader)),
        ]),
        section("", links),
        section(
            "Plain text",
            ui![card(ui![text(e.text).style(bui::TextStyle::Mono)])]
        )
    ];
    Ok(outbox_screen(dispatch, body))
}

fn message_button(message: Uuid) -> Component {
    button(
        "The message",
        Action::navigate(format!("/admin/messages/{message}")),
    )
    .into()
}

fn outbox_screen(dispatch: Uuid, body: Vec<Component>) -> Screen {
    Screen::push(
        "messaging_admin_outbox_item",
        format!("/admin/outbox/{dispatch}"),
    )
    .title("Outbox")
    .refresh_on([super::key()])
    .body(body)
}

/// What a link to a kept email's HTML signs (never an unsubscribe token, which starts with a user id).
fn html_link(dispatch: Uuid, expires: i64) -> String {
    format!("outbox-html.{dispatch}.{expires}")
}

#[derive(serde::Deserialize)]
pub struct HtmlLink {
    expires: i64,
    sig: String,
}

/// `GET /v1/admin/outbox/{dispatch}/html`: the kept email as its recipient's mail app would get it
/// for whoever has a live link from [`outbox_item`]. The page may not run scripts or load anything but images.
pub async fn outbox_html(
    State(state): State<AppState>,
    Path(dispatch): Path<Uuid>,
    Query(link): Query<HtmlLink>,
) -> Result<Response, ApiError> {
    let good = link.expires > OffsetDateTime::now_utc().unix_timestamp()
        && state
            .config
            .unsubscribe_secret()
            .and_then(|s| signature(s, &html_link(dispatch, link.expires)))
            .is_some_and(|sig| same(&sig, &link.sig));
    if !good {
        return Err(ApiError::Forbidden);
    }
    let (Content::Email(e), _, _) = kept(&state.db, dispatch).await? else {
        return Err(ApiError::NotFound);
    };
    Ok((
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; img-src https: data:; style-src 'unsafe-inline'",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        e.html,
    )
        .into_response())
}
