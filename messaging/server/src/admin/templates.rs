//! The admin's Templates screens (messaging/docs/messaging.md §11): each message template's definition, the
//! status of every copy revision received from the CMS (with its problems), and a preview per channel of
//! the copy in use, rendered with the template's sample.
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/templates` | Every template with its copy status; copy for no known template |
//! | `/admin/templates/{id}` | Definition, parameters, copy revisions, preview of the copy in use |
//! | `/admin/templates/{id}/copies/{document}/{rev}` | One revision: its problems and its preview |

use std::collections::BTreeMap;

use bui::{Action, Component, DisplayValue, Icon, Screen, Tone, build::*, ui};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::{
    cms::{self, CopyRow},
    copy::REF_PREFIX,
    error::ApiError,
    render::{self, Site, device::Notification},
    templates::{Template, params},
    ui::Ctx,
};

/// The name the preview gives every `user` parameter.
const SAMPLE_NAME: &str = "Ana López";

fn when(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(
        t.format(&Rfc3339).unwrap_or_default(),
        bui::DateStyle::Relative,
    )
}

fn channels(t: &Template) -> String {
    std::iter::once("inbox")
        .chain(t.external.iter().map(|c| c.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn template<'a>(ctx: &'a Ctx, id: &str) -> Result<&'a Template, ApiError> {
    ctx.state.templates.get(id).ok_or(ApiError::NotFound)
}

pub async fn templates_list(ctx: &Ctx) -> Result<Screen, ApiError> {
    let statuses: BTreeMap<String, cms::Status> = cms::statuses(ctx.db())
        .await?
        .into_iter()
        .map(|s| (s.template.clone(), s))
        .collect();
    let rows: Vec<bui::Row> = ctx
        .state
        .templates
        .all()
        .map(|t| {
            let s = statuses.get(&t.id);
            let b = match s {
                Some(s) if s.newest_refused => badge("Newest copy refused", Tone::Danger),
                Some(cms::Status {
                    in_use: Some(rev), ..
                }) => badge(format!("Copy v{rev}"), Tone::Positive),
                _ => badge("No copy", Tone::Warning),
            };
            row(t.id.clone())
                .subtitle(format!(
                    "{} · {} · {}",
                    t.name,
                    t.category.as_str(),
                    channels(t)
                ))
                .icon(Icon::Mail)
                .badge(b)
                .action(Action::navigate(format!("/admin/templates/{}", t.id)))
        })
        .collect();
    let orphans: Vec<bui::Row> = statuses
        .keys()
        .filter(|id| ctx.state.templates.get(id).is_none())
        .map(|id| {
            row(format!("{REF_PREFIX}{id}"))
                .subtitle("A messaging.copy document names a template that does not exist.")
                .icon(Icon::Warning)
        })
        .collect();
    let mut body = vec![
        section(
            "Templates",
            ui![list(rows).empty(empty_state("No templates").icon(Icon::Mail))],
        )
        .into(),
    ];
    if !orphans.is_empty() {
        body.push(section("Copy for no template", ui![list(orphans)]).into());
    }
    Ok(
        Screen::push("messaging_admin_templates", "/admin/templates")
            .title("Templates")
            .refresh_on([super::key()])
            .body(body),
    )
}

fn revision_row(t: &Template, c: &CopyRow, in_use: Option<(Uuid, i32)>) -> bui::Row {
    let (label, tone) = if c.withdrawn_at.is_some() {
        ("Withdrawn", Tone::Neutral)
    } else if !c.valid {
        ("Refused", Tone::Danger)
    } else if in_use == Some((c.document_id, c.rev)) {
        ("In use", Tone::Positive)
    } else {
        ("Valid", Tone::Neutral)
    };
    let mut r = row(format!("Version {}", c.rev))
        .trailing_value(when(c.received_at))
        .badge(badge(label, tone))
        .action(Action::navigate(format!(
            "/admin/templates/{}/copies/{}/{}",
            t.id, c.document_id, c.rev
        )));
    if !c.problems.is_empty() {
        r = r.subtitle(c.problems.join(" "));
    }
    r
}

/// The preview of `copy` for `t` with its sample, per channel.
fn preview(ctx: &Ctx, t: &Template, c: &CopyRow) -> Vec<Component> {
    preview_with(ctx, t, c, &t.sample, "sample")
}

/// The preview of `copy` for `t` with `given` parameters (`what` names them in a refusal), per channel;
/// every `user` parameter shows a sample name.
pub fn preview_with(
    ctx: &Ctx,
    t: &Template,
    c: &CopyRow,
    given: &serde_json::Map<String, serde_json::Value>,
    what: &str,
) -> Vec<Component> {
    let host = ctx.config().public_host();
    let values = match t.check_params(given, host) {
        Ok(v) => v,
        Err(e) => {
            return vec![
                banner(
                    Tone::Danger,
                    format!("The {what} is not valid: {}", e.join(" ")),
                )
                .into(),
            ];
        }
    };
    let names: BTreeMap<Uuid, String> = params::users(&values)
        .into_iter()
        .map(|id| (id, SAMPLE_NAME.to_owned()))
        .collect();
    let r = render::render(
        t,
        &c.fields,
        &values,
        &names,
        Site {
            origin: &ctx.config().public_origin,
            host,
            help: &ctx.config().help_url(),
        },
    );
    let mut inbox: Vec<Component> = vec![title(r.inbox.title).into()];
    inbox.extend(r.inbox.body);
    if let Some(link) = &r.inbox.link {
        inbox.push(caption(format!("Opens {link}")).into());
    }
    let mut out = vec![section("Inbox", vec![card(inbox).into()]).into()];
    if let Some(e) = r.email {
        out.push(
            section(
                "Email",
                ui![
                    key_value([
                        ("Subject".to_owned(), DisplayValue::text(e.subject)),
                        ("Preheader".to_owned(), DisplayValue::text(e.preheader)),
                    ]),
                    card(ui![text(e.text).style(bui::TextStyle::Mono)])
                ],
            )
            .into(),
        );
    }
    if let Some(d) = r.device {
        out.push(match d {
            Ok(n) => device_section(&n),
            Err(why) => banner(Tone::Danger, format!("Devices get nothing: {why}.")).into(),
        });
    }
    out
}

/// A notification as a mosaic device shows it, with what a tap opens.
pub fn device_section(n: &Notification) -> Component {
    section(
        "Device",
        ui![
            card(ui![title(n.title.clone()), text(n.text.clone())]),
            key_value([
                (
                    "Opens".to_owned(),
                    DisplayValue::text(format!("{} at {}", n.app, n.route)),
                ),
                ("Sound".to_owned(), DisplayValue::text(n.sound.as_str())),
            ])
        ],
    )
    .into()
}

pub async fn detail(ctx: &Ctx, id: &str) -> Result<Screen, ApiError> {
    let t = template(ctx, id)?;
    let limit = ctx.config().limits.admin.page_size;
    let revisions = cms::revisions(ctx.db(), &t.id, limit).await?;
    let in_use = cms::in_use(ctx.db(), &t.id).await?;
    let mut body: Vec<Component> = Vec::new();
    if in_use.is_none() {
        body.push(
            banner(
                Tone::Warning,
                format!(
                    "Messages of this template wait (message-plan retries) until the CMS sends valid \
                     wording: a messaging.copy document named {REF_PREFIX}{}.",
                    t.id
                ),
            )
            .title("No copy in use")
            .into(),
        );
    }
    body.push(
        key_value([
            ("Name".to_owned(), DisplayValue::text(t.name.clone())),
            (
                "Category".to_owned(),
                DisplayValue::text(t.category.as_str()),
            ),
            ("Channels".to_owned(), DisplayValue::text(channels(t))),
            (
                "Senders".to_owned(),
                DisplayValue::text(t.senders.join(", ")),
            ),
            (
                "Reaches people who never signed in".to_owned(),
                DisplayValue::text(if t.reach_never_signed_in { "Yes" } else { "No" }),
            ),
            (
                "Link".to_owned(),
                DisplayValue::text(t.link.clone().unwrap_or_else(|| "—".into())),
            ),
        ])
        .into(),
    );
    let params: Vec<bui::Row> = t
        .params
        .iter()
        .map(|p| {
            row(format!("{{{{{}}}}}", p.name)).subtitle(format!(
                "{}{}",
                p.kind.as_str(),
                if p.required { ", required" } else { "" }
            ))
        })
        .collect();
    body.push(
        section(
            "Parameters",
            ui![list(params).empty(empty_state("No parameters"))],
        )
        .into(),
    );
    let current = in_use.as_ref().map(|c| (c.document_id, c.rev));
    let rows: Vec<bui::Row> = revisions
        .iter()
        .map(|c| revision_row(t, c, current))
        .collect();
    body.push(
        section(
            "Copy",
            ui![list(rows)
                .empty(empty_state("Nothing received from the CMS yet").icon(Icon::Inbox))],
        )
        .into(),
    );
    if let Some(c) = &in_use {
        body.push(
            caption(format!(
                "Preview of version {} with the template's sample",
                c.rev
            ))
            .into(),
        );
        body.extend(preview(ctx, t, c));
    }
    Ok(Screen::push(
        "messaging_admin_template",
        format!("/admin/templates/{}", t.id),
    )
    .title(t.id.clone())
    .refresh_on([super::key()])
    .body(body))
}

pub async fn revision(ctx: &Ctx, id: &str, document: &str, rev: &str) -> Result<Screen, ApiError> {
    let t = template(ctx, id)?;
    let document: Uuid = document.parse().map_err(|_| ApiError::NotFound)?;
    let rev: i32 = rev.parse().map_err(|_| ApiError::NotFound)?;
    let c = cms::revision(ctx.db(), document, rev)
        .await?
        .filter(|c| c.template == t.id)
        .ok_or(ApiError::NotFound)?;
    let mut body: Vec<Component> = Vec::new();
    if c.problems.is_empty() {
        body.push(banner(Tone::Positive, "This wording is valid for the template.").into());
    } else {
        body.push(
            banner(Tone::Danger, c.problems.join(" "))
                .title("Refused: messages keep the last valid version")
                .into(),
        );
    }
    let mut facts = vec![
        ("Received".to_owned(), when(c.received_at)),
        (
            "CMS document".to_owned(),
            DisplayValue::text(c.document_id.to_string()),
        ),
    ];
    if let Some(w) = c.withdrawn_at {
        facts.push(("Withdrawn".to_owned(), when(w)));
    }
    body.push(key_value(facts).into());
    body.extend(preview(ctx, t, &c));
    Ok(Screen::push(
        "messaging_admin_copy",
        format!("/admin/templates/{}/copies/{document}/{rev}", t.id),
    )
    .title(format!("{} · version {rev}", t.id))
    .refresh_on([super::key()])
    .body(body))
}
