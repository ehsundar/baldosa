//! The admin's Campaigns (messaging/docs/messaging.md §9, §11); the fan-out is [`crate::campaigns`].
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/campaigns[?page]` | Campaigns, newest first |
//! | `/admin/campaigns/new[?template]` | Compose: a template messaging may send, then its parameters and the audience |
//! | `/admin/campaigns/{id}` | Its audience, progress and counts, a preview with its parameters, and what can be done now (with **Refresh progress** while it is under way; it also refetches when it reappears) |
//!
//! | Action | Does |
//! |---|---|
//! | `admin.campaign.compose` | `template` → the compose screen for it |
//! | `admin.campaign.create` | `template`, `name`, `p_<param>`, `audience`, `role`, `ids` → a draft |
//! | `admin.campaign.test` | `id` → the message to the admin's own id, marked `[test]` |
//! | `admin.campaign.start` | `id` → running now (a draft or a scheduled campaign) |
//! | `admin.campaign.schedule` | `id`, `at` (RFC 3339) → scheduled (a draft or a scheduled campaign) |
//! | `admin.campaign.pause` · `admin.campaign.resume` | `id` → stops after the current page · goes on from where it stopped |
//! | `admin.campaign.cancel` | `id` → cancelled; its messages not yet planned are skipped |
//!
//! Every action is recorded in `admin_log`.

use std::collections::BTreeMap;

use bui::{
    Action, ActionResult, Component, DisplayValue, Icon, Params, Screen, Tone, build::*, ui,
};
use serde_json::{Map, Value, json};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    campaigns::{self, Audience, Request},
    error::{ActionError, ApiError, invalid, refused},
    templates::{Channel, ParamType, Template},
    ui::Ctx,
};

/// Every campaign action.
pub const ACTIONS: [&str; 8] = [
    "admin.campaign.compose",
    "admin.campaign.create",
    "admin.campaign.test",
    "admin.campaign.start",
    "admin.campaign.schedule",
    "admin.campaign.pause",
    "admin.campaign.resume",
    "admin.campaign.cancel",
];

/// Longest campaign name.
const NAME_MAX_CHARS: usize = 120;

fn when(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(
        t.format(&Rfc3339).unwrap_or_default(),
        bui::DateStyle::Relative,
    )
}

fn status_badge(status: &str) -> bui::Badge {
    let tone = match status {
        "running" | "done" => Tone::Positive,
        "scheduled" => Tone::Info,
        "paused" => Tone::Warning,
        _ => Tone::Neutral,
    };
    badge(status.to_owned(), tone)
}

fn route(id: Uuid) -> String {
    format!("/admin/campaigns/{id}")
}

pub async fn campaigns_list(
    ctx: &Ctx,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.admin.page_size;
    let page: i64 = match query.get("page") {
        None => 1,
        Some(p) => p
            .parse()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or(ApiError::NotFound)?,
    };
    let rows = sqlx::query!(
        "SELECT id, name, template, status, requested, created_at, scheduled_at
           FROM campaigns ORDER BY created_at DESC, id DESC LIMIT $1 OFFSET $2",
        size + 1,
        (page - 1).saturating_mul(size)
    )
    .fetch_all(ctx.db())
    .await?;
    let more = rows.len() > usize::try_from(size).unwrap_or(usize::MAX);
    let items: Vec<bui::Row> = rows
        .iter()
        .take(usize::try_from(size).unwrap_or(0))
        .map(|c| {
            let at = match (c.status.as_str(), c.scheduled_at) {
                ("scheduled", Some(at)) => at,
                _ => c.created_at,
            };
            row(c.name.clone())
                .subtitle(format!("{} · {} requested", c.template, c.requested))
                .badge(status_badge(&c.status))
                .trailing_value(when(at))
                .action(Action::navigate(route(c.id)))
        })
        .collect();
    let mut l = list(items)
        .id("campaigns")
        .empty(empty_state("No campaigns yet").icon(Icon::Mail));
    if more {
        l = l.next(format!("/admin/campaigns?page={}", page + 1), 3);
    }
    Ok(
        Screen::push("messaging_admin_campaigns", "/admin/campaigns")
            .title("Campaigns")
            .refresh_on([super::key()])
            .body(ui![
                button("New campaign", Action::navigate("/admin/campaigns/new"))
                    .primary()
                    .icon(Icon::Add),
                l
            ]),
    )
}

fn sendable_template<'a>(ctx: &'a Ctx, id: &str) -> Option<&'a Template> {
    ctx.state
        .templates
        .get(id)
        .filter(|t| campaigns::sendable(t))
}

/// The form field of a parameter.
fn param_field(t: &Template, p: &crate::templates::Param, me: Uuid) -> Component {
    let name = format!("p_{}", p.name);
    let help = match p.kind {
        ParamType::Text => format!(
            "Text{}, the same for everyone.",
            p.max_len
                .map(|n| format!(", at most {n} characters"))
                .unwrap_or_default()
        ),
        ParamType::Integer | ParamType::Coins => "A whole number.".into(),
        ParamType::Datetime => "RFC 3339, e.g. 2026-12-24T18:00:00Z.".into(),
        ParamType::Url => format!("A https link on {}.", "this site"),
        ParamType::User => "A user id, shown as their name; yours by default.".into(),
    };
    let sample = t.sample.get(&p.name).map(|v| match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    let mut f = text_field(name, p.name.as_str()).help(help);
    if p.kind == ParamType::User {
        f = f.value(me.to_string());
    } else if let Some(s) = sample {
        f = f.placeholder(s);
    }
    if p.required {
        f = f.required();
    }
    if p.kind == ParamType::Url {
        f = f.keyboard(bui::Keyboard::Url);
    }
    f.into()
}

pub async fn compose(ctx: &Ctx, query: &BTreeMap<String, String>) -> Result<Screen, ApiError> {
    let me = ctx.signed_in()?.user_id;
    let chosen = query.get("template").filter(|t| !t.is_empty());
    let screen = Screen::push("messaging_admin_campaign_new", "/admin/campaigns/new")
        .title("New campaign")
        .refresh_on([super::key()]);
    let Some(t) = chosen
        .map(|id| sendable_template(ctx, id).ok_or(ApiError::NotFound))
        .transpose()?
    else {
        let options: Vec<_> = ctx
            .state
            .templates
            .all()
            .filter(|t| campaigns::sendable(t))
            .map(|t| {
                option(t.id.clone(), t.name.clone()).detail(format!(
                    "{} · {}",
                    t.id,
                    t.category.as_str()
                ))
            })
            .collect();
        return Ok(screen.body(ui![
            caption("Templates messaging may send that are not transactional. Their wording is the CMS's."),
            form(
                "template",
                ui![
                    choice("template", "Template", options).required(),
                    button("Continue", Action::submit("admin.campaign.compose")).primary()
                ]
            )
        ]));
    };
    let mut fields: Vec<Component> = vec![
        hidden("template", t.id.clone()).into(),
        text_field("name", "Name")
            .help("For the admin only.")
            .required()
            .into(),
    ];
    fields.extend(t.params.iter().map(|p| param_field(t, p, me)));
    let mut audiences = vec![
        option("ids", "Pasted user ids"),
        option("role", "Everyone with a role"),
        option("everyone", "Everyone"),
    ];
    if t.reach_never_signed_in {
        audiences.push(option("imported", "Imported people who never signed in"));
    }
    let max = ctx.config().limits.messaging.campaign_ids_max;
    fields.extend(ui![
        choice("audience", "Audience", audiences)
            .required()
            .style(bui::ChoiceStyle::Menu),
        text_field("role", "Role")
            .placeholder("member")
            .help("Only for \"Everyone with a role\", which needs it."),
        text_area("ids", "User ids")
            .help(format!(
                "Only for \"Pasted user ids\", which needs them: one per line, or separated by commas; at most {max}."
            ))
            .lines(6),
        button("Save as draft", Action::submit("admin.campaign.create")).primary()
    ]);
    let reach = if t.reach_never_signed_in {
        "It reaches people who never signed in."
    } else {
        "People who never signed in are left out."
    };
    Ok(screen.body(ui![
        key_value([
            ("Template".to_owned(), DisplayValue::text(t.id.clone())),
            ("Category".to_owned(), DisplayValue::text(t.category.as_str())),
        ]),
        caption(format!(
            "Consent decides at sending time who also gets it outside the inbox; everyone in the audience gets the inbox item. {reach}"
        )),
        form("campaign", fields)
    ]))
}

pub async fn detail(ctx: &Ctx, id: &str) -> Result<Screen, ApiError> {
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let c = sqlx::query!(
        "SELECT name, template, params, audience, status, scheduled_at, requested, created_by,
                created_at, started_at, finished_at
           FROM campaigns WHERE id = $1",
        id
    )
    .fetch_optional(ctx.db())
    .await?
    .ok_or(ApiError::NotFound)?;
    let audience: Option<Audience> = serde_json::from_value(c.audience).ok();
    let pasted = if audience == Some(Audience::Ids) {
        Some(
            sqlx::query_scalar!(
                r#"SELECT count(*) AS "n!" FROM campaign_recipients WHERE campaign_id = $1"#,
                id
            )
            .fetch_one(ctx.db())
            .await?,
        )
    } else {
        None
    };
    let mut body: Vec<Component> = Vec::new();
    let t = ctx.state.templates.get(&c.template);
    if t.is_none() {
        body.push(banner(Tone::Danger, "Its template no longer exists.").into());
    }
    let mut facts = vec![
        (
            "Template".to_owned(),
            DisplayValue::text(c.template.clone()),
        ),
        (
            "Audience".to_owned(),
            DisplayValue::text(match (&audience, pasted) {
                (Some(a), Some(n)) => format!("{} ({n})", a.describe()),
                (Some(a), None) => {
                    format!("{} (as identity lists them when it runs)", a.describe())
                }
                (None, _) => "Unreadable".to_owned(),
            }),
        ),
        ("Status".to_owned(), DisplayValue::text(c.status.clone())),
        (
            "Requested".to_owned(),
            DisplayValue::text(c.requested.to_string()),
        ),
        ("Created".to_owned(), when(c.created_at)),
        (
            "Created by".to_owned(),
            DisplayValue::text(c.created_by.to_string()),
        ),
    ];
    if let Some(at) = c.scheduled_at {
        facts.push(("Scheduled for".to_owned(), when(at)));
    }
    if let Some(at) = c.started_at {
        facts.push(("Started".to_owned(), when(at)));
    }
    if let Some(at) = c.finished_at {
        facts.push(("Finished".to_owned(), when(at)));
    }
    body.push(key_value(facts).into());

    let counts = sqlx::query!(
        r#"SELECT 'messages ' || status AS "what!", count(*) AS "n!" FROM messages
            WHERE campaign_id = $1 AND NOT test GROUP BY status
           UNION ALL
           SELECT d.channel || ' ' || d.status, count(*) FROM dispatches d
             JOIN messages m ON m.id = d.message_id
            WHERE m.campaign_id = $1 AND NOT m.test GROUP BY d.channel, d.status
           ORDER BY 1"#,
        id
    )
    .fetch_all(ctx.db())
    .await?;
    let counts: Vec<_> = counts
        .into_iter()
        .map(|r| (r.what, DisplayValue::text(r.n.to_string())))
        .collect();
    body.push(if counts.is_empty() {
        section("Progress", ui![caption("Nothing requested yet.")]).into()
    } else {
        section(
            "Progress",
            ui![
                key_value(counts),
                link(
                    "Its messages",
                    Action::navigate(format!("/admin/messages?campaign={id}"))
                )
            ],
        )
        .into()
    });

    let mut actions = actions_for(id, &c.status);
    // BUI screens do not poll: while it is under way, the progress is a button away.
    let under_way = matches!(c.status.as_str(), "scheduled" | "running" | "paused");
    if under_way {
        actions.insert(
            0,
            button("Refresh progress", Action::refresh([super::key()]))
                .icon(Icon::Refresh)
                .into(),
        );
    }
    if !actions.is_empty() {
        body.push(section("Do", actions).into());
    }

    if let Some(t) = t {
        let params = match &c.params {
            Value::Object(o) => o.clone(),
            _ => Map::new(),
        };
        match crate::cms::in_use(ctx.db(), &t.id).await? {
            Some(copy) => {
                body.push(
                    caption(format!(
                        "Preview with its parameters (copy version {})",
                        copy.rev
                    ))
                    .into(),
                );
                body.extend(super::templates::preview_with(
                    ctx,
                    t,
                    &copy,
                    &params,
                    "campaign's parameters",
                ));
            }
            None => body.push(
                banner(
                    Tone::Warning,
                    "Its template has no valid copy: messages wait until the CMS sends some.",
                )
                .into(),
            ),
        }
    }
    Ok(Screen::push("messaging_admin_campaign", route(id))
        .title(c.name)
        .refresh_on_appear()
        .refresh_on([super::key()])
        .body(body))
}

fn id_form(id: Uuid, form_id: &str, extra: Vec<Component>, b: bui::Button) -> Component {
    let mut children: Vec<Component> = vec![hidden("id", id.to_string()).into()];
    children.extend(extra);
    children.push(b.into());
    form(form_id, children).into()
}

/// What the admin can do with a campaign in `status`.
fn actions_for(id: Uuid, status: &str) -> Vec<Component> {
    let test = || {
        id_form(
            id,
            "test",
            vec![],
            button("Send me a test", Action::submit("admin.campaign.test")).icon(Icon::Mail),
        )
    };
    let start = || {
        id_form(
            id,
            "start",
            vec![],
            button("Start now", Action::submit("admin.campaign.start"))
                .primary()
                .confirm(
                    confirm("Start the campaign now?", "Start", "Not yet")
                        .message("Messages go out at once, paced; it can be paused or cancelled."),
                ),
        )
    };
    let schedule = || {
        id_form(
            id,
            "schedule",
            ui![text_field("at", "Start at").help("RFC 3339, e.g. 2026-12-24T09:00:00Z.")],
            button("Schedule", Action::submit("admin.campaign.schedule")),
        )
    };
    let cancel = || {
        id_form(
            id,
            "cancel",
            vec![],
            button(
                "Cancel the campaign",
                Action::submit("admin.campaign.cancel"),
            )
            .destructive()
            .confirm(
                confirm("Cancel the campaign?", "Cancel it", "Keep it")
                    .message("Messages not yet planned are skipped; this cannot be undone.")
                    .destructive(),
            ),
        )
    };
    match status {
        "draft" | "scheduled" => vec![test(), start(), schedule(), cancel()],
        "running" => vec![
            id_form(
                id,
                "pause",
                vec![],
                button("Pause", Action::submit("admin.campaign.pause")),
            ),
            cancel(),
        ],
        "paused" => vec![
            id_form(
                id,
                "resume",
                vec![],
                button("Resume", Action::submit("admin.campaign.resume")).primary(),
            ),
            cancel(),
        ],
        _ => Vec::new(),
    }
}

/// A form value as the parameter's JSON (`None`: left empty).
fn param_value(kind: ParamType, raw: &str) -> Result<Option<Value>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(match kind {
        ParamType::Integer | ParamType::Coins => Value::from(
            raw.parse::<i64>()
                .map_err(|_| "A whole number.".to_owned())?,
        ),
        _ => Value::String(raw.to_owned()),
    }))
}

/// Pasted user ids: one per line or separated by commas or spaces, deduplicated, in order.
fn parse_ids(raw: &str, max: usize) -> Result<Vec<Uuid>, String> {
    let mut ids = Vec::new();
    for part in raw
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
    {
        ids.push(
            part.parse::<Uuid>()
                .map_err(|_| format!("{part} is not a user id."))?,
        );
    }
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Err("Paste at least one user id.".into());
    }
    if ids.len() > max {
        return Err(format!(
            "At most {max} ids; for more, use a role or everyone."
        ));
    }
    Ok(ids)
}

fn campaign_id(p: &Params) -> Result<Uuid, ActionError> {
    super::text(p, "id")?
        .parse()
        .map_err(|_| ApiError::NotFound.into())
}

async fn log(
    conn: &mut sqlx::PgConnection,
    actor: Uuid,
    action: &str,
    id: Uuid,
    details: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO admin_log (actor, action, target, details) VALUES ($1, $2, $3, $4)",
        actor,
        action,
        id.to_string(),
        details
    )
    .execute(conn)
    .await?;
    Ok(())
}

fn done(text: impl Into<String>) -> ActionResult {
    ActionResult::ok()
        .toast(text, Tone::Positive)
        .invalidate([super::key()])
}

fn not_now(status: &str) -> ActionError {
    refused(
        "conflict",
        format!("Not possible while the campaign is {status}."),
    )
}

pub async fn run(ctx: &Ctx, action_id: &str, p: &Params) -> Result<ActionResult, ActionError> {
    let me = ctx.signed_in()?.user_id;
    match action_id {
        "admin.campaign.compose" => {
            let t = super::text(p, "template")?;
            if sendable_template(ctx, &t).is_none() {
                return Err(invalid("template", "Choose a template."));
            }
            Ok(ActionResult::ok().then(Action::navigate(format!(
                "/admin/campaigns/new?template={t}"
            ))))
        }
        "admin.campaign.create" => create(ctx, me, p).await,
        "admin.campaign.test" => test(ctx, me, campaign_id(p)?).await,
        "admin.campaign.start" => start(ctx, me, campaign_id(p)?).await,
        "admin.campaign.schedule" => schedule(ctx, me, p).await,
        "admin.campaign.pause" => {
            let id = campaign_id(p)?;
            change(ctx, me, id, "pause", &["running"], "paused").await?;
            Ok(done("Paused after the current page."))
        }
        "admin.campaign.resume" => resume(ctx, me, campaign_id(p)?).await,
        "admin.campaign.cancel" => {
            let id = campaign_id(p)?;
            change(
                ctx,
                me,
                id,
                "cancel",
                &["draft", "scheduled", "running", "paused"],
                "cancelled",
            )
            .await?;
            Ok(done("Cancelled."))
        }
        _ => Err(ApiError::NotFound.into()),
    }
}

async fn create(ctx: &Ctx, me: Uuid, p: &Params) -> Result<ActionResult, ActionError> {
    let tid = super::text(p, "template")?;
    let t =
        sendable_template(ctx, &tid).ok_or_else(|| invalid("template", "Choose a template."))?;
    let name = super::text(p, "name")?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX_CHARS {
        return Err(invalid(
            "name",
            format!("A name of 1 to {NAME_MAX_CHARS} characters."),
        ));
    }
    let mut params = Map::new();
    for param in &t.params {
        let field = format!("p_{}", param.name);
        if let Some(v) =
            param_value(param.kind, &super::text(p, &field)?).map_err(|m| invalid(&field, m))?
        {
            params.insert(param.name.clone(), v);
        }
    }
    if let Err(problems) = t.check_params(&params, ctx.config().public_host()) {
        // Name the first parameter a problem mentions.
        let field = t
            .params
            .iter()
            .find(|q| problems.iter().any(|m| m.starts_with(&q.name)))
            .map_or_else(|| "name".to_owned(), |q| format!("p_{}", q.name));
        return Err(invalid(&field, problems.join(" ")));
    }
    let limits = &ctx.config().limits.messaging;
    if serde_json::to_vec(&params).map_or(usize::MAX, |b| b.len()) > limits.params_bytes {
        return Err(invalid("name", "The parameters are too long."));
    }
    let (audience, ids) = match super::text(p, "audience")?.as_str() {
        "ids" => {
            let ids = parse_ids(&super::text(p, "ids")?, limits.campaign_ids_max)
                .map_err(|m| invalid("ids", m))?;
            (Audience::Ids, ids)
        }
        "role" => {
            let role = super::text(p, "role")?.trim().to_owned();
            if !campaigns::is_role(&role) {
                return Err(invalid("role", "A role name, such as member."));
            }
            (Audience::Role { role }, Vec::new())
        }
        "everyone" => (Audience::Everyone, Vec::new()),
        "imported" if t.reach_never_signed_in => (Audience::Imported, Vec::new()),
        _ => return Err(invalid("audience", "Choose an audience.")),
    };
    let id = Uuid::now_v7();
    let audience_json =
        serde_json::to_value(&audience).map_err(|e| ApiError::Internal(e.into()))?;
    let mut tx = ctx.db().begin().await?;
    sqlx::query!(
        "INSERT INTO campaigns (id, name, template, params, audience, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
        id,
        name,
        t.id,
        Value::Object(params),
        audience_json,
        me
    )
    .execute(&mut *tx)
    .await?;
    if !ids.is_empty() {
        sqlx::query!(
            "INSERT INTO campaign_recipients (campaign_id, user_id) SELECT $1, unnest($2::uuid[])",
            id,
            &ids
        )
        .execute(&mut *tx)
        .await?;
    }
    log(
        &mut tx,
        me,
        "campaign.create",
        id,
        json!({ "template": t.id, "audience": audience_json }),
    )
    .await?;
    tx.commit().await?;
    Ok(done("Saved as a draft.").then(Action::navigate(route(id))))
}

/// The campaign's template and parameters, for a test.
async fn test(ctx: &Ctx, me: Uuid, id: Uuid) -> Result<ActionResult, ActionError> {
    let c = sqlx::query!("SELECT template, params FROM campaigns WHERE id = $1", id)
        .fetch_optional(ctx.db())
        .await?
        .ok_or(ApiError::NotFound)?;
    let t = ctx
        .state
        .templates
        .get(&c.template)
        .ok_or_else(|| refused("unknown_template", "Its template no longer exists."))?;
    let mut tx = ctx.db().begin().await?;
    campaigns::request(
        &mut tx,
        &ctx.state.publisher,
        &Request {
            campaign: id,
            template: t,
            params: &c.params,
            test: true,
        },
        &[me],
        OffsetDateTime::now_utc(),
        None,
    )
    .await?;
    log(&mut tx, me, "campaign.test", id, json!({})).await?;
    tx.commit().await?;
    let to: Vec<&str> = std::iter::once("inbox")
        .chain(t.external.iter().map(|c| match c {
            Channel::Inbox => "inbox",
            Channel::Email => "email",
            Channel::Device => "devices",
        }))
        .collect();
    Ok(done(format!(
        "A test is on its way to your {}.",
        to.join(" and ")
    )))
}

/// Moves a campaign from one of `from` to `to` (recorded as `action`); refused when it is elsewhere.
async fn change(
    ctx: &Ctx,
    me: Uuid,
    id: Uuid,
    action: &str,
    from: &[&str],
    to: &str,
) -> Result<(), ActionError> {
    let from: Vec<String> = from.iter().map(|s| (*s).to_owned()).collect();
    let mut tx = ctx.db().begin().await?;
    let changed = sqlx::query_scalar!(
        "UPDATE campaigns SET status = $3,
                finished_at = CASE WHEN $3 = 'cancelled' THEN now() ELSE finished_at END
          WHERE id = $1 AND status = ANY($2) RETURNING id",
        id,
        &from,
        to
    )
    .fetch_optional(&mut *tx)
    .await?;
    if changed.is_none() {
        return Err(current_refusal(ctx, id).await);
    }
    log(&mut tx, me, &format!("campaign.{action}"), id, json!({})).await?;
    tx.commit().await?;
    Ok(())
}

async fn current_refusal(ctx: &Ctx, id: Uuid) -> ActionError {
    match sqlx::query_scalar!("SELECT status FROM campaigns WHERE id = $1", id)
        .fetch_optional(ctx.db())
        .await
    {
        Ok(Some(s)) => not_now(&s),
        Ok(None) => ApiError::NotFound.into(),
        Err(e) => e.into(),
    }
}

/// `draft`/`scheduled`/`paused` → `running` with a new generation; its first page is published.
async fn run_now(
    ctx: &Ctx,
    me: Uuid,
    id: Uuid,
    action: &str,
    from: &[&str],
) -> Result<(), ActionError> {
    let from: Vec<String> = from.iter().map(|s| (*s).to_owned()).collect();
    let mut tx = ctx.db().begin().await?;
    let generation = sqlx::query_scalar!(
        "UPDATE campaigns SET status = 'running', generation = generation + 1,
                started_at = coalesce(started_at, now())
          WHERE id = $1 AND status = ANY($2) RETURNING generation",
        id,
        &from
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(generation) = generation else {
        return Err(current_refusal(ctx, id).await);
    };
    ctx.state
        .publisher
        .publish(
            &mut tx,
            campaigns::page_message(id, generation, action, None),
        )
        .await?;
    log(
        &mut tx,
        me,
        &format!("campaign.{action}"),
        id,
        json!({ "generation": generation }),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn start(ctx: &Ctx, me: Uuid, id: Uuid) -> Result<ActionResult, ActionError> {
    run_now(ctx, me, id, "start", &["draft", "scheduled"]).await?;
    Ok(done("Started: messages go out paced."))
}

async fn resume(ctx: &Ctx, me: Uuid, id: Uuid) -> Result<ActionResult, ActionError> {
    run_now(ctx, me, id, "resume", &["paused"]).await?;
    Ok(done("Resumed from where it stopped."))
}

async fn schedule(ctx: &Ctx, me: Uuid, p: &Params) -> Result<ActionResult, ActionError> {
    let id = campaign_id(p)?;
    let raw = super::text(p, "at")?;
    let at = OffsetDateTime::parse(raw.trim(), &Rfc3339)
        .map_err(|_| invalid("at", "A date and time such as 2026-12-24T09:00:00Z."))?;
    let now = OffsetDateTime::now_utc();
    let days = ctx.config().limits.messaging.max_delay_days;
    if at <= now || at > now + Duration::days(days) {
        return Err(invalid("at", format!("A time in the next {days} days.")));
    }
    let mut tx = ctx.db().begin().await?;
    let generation = sqlx::query_scalar!(
        "UPDATE campaigns SET status = 'scheduled', scheduled_at = $2, generation = generation + 1
          WHERE id = $1 AND status IN ('draft', 'scheduled') RETURNING generation",
        id,
        at
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(generation) = generation else {
        return Err(current_refusal(ctx, id).await);
    };
    ctx.state
        .publisher
        .publish(&mut tx, campaigns::start_message(id, generation, at))
        .await?;
    log(
        &mut tx,
        me,
        "campaign.schedule",
        id,
        json!({ "at": at.format(&Rfc3339).unwrap_or_default(), "generation": generation }),
    )
    .await?;
    tx.commit().await?;
    Ok(done("Scheduled."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_ids_are_parsed() {
        let a = "01930000-0000-7000-8000-000000000002";
        let b = "01930000-0000-7000-8000-000000000001";
        let ids = parse_ids(&format!("{a},\n{b} {a}\n"), 10).unwrap();
        assert_eq!(
            ids,
            vec![b.parse::<Uuid>().unwrap(), a.parse::<Uuid>().unwrap()]
        );
        assert!(parse_ids("", 10).is_err());
        assert!(parse_ids("nope", 10).is_err());
        assert!(parse_ids(&format!("{a} {b}"), 1).is_err());
    }

    #[test]
    fn form_values_become_parameters() {
        assert_eq!(param_value(ParamType::Integer, " 12 "), Ok(Some(json!(12))));
        assert!(param_value(ParamType::Integer, "x").is_err());
        assert_eq!(param_value(ParamType::Text, "  "), Ok(None));
        assert_eq!(
            param_value(ParamType::Url, "https://a"),
            Ok(Some(json!("https://a")))
        );
    }
}
