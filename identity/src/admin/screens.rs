//! The Platform section's screens (identity/docs/identity.md §13). [`super::screen`] has already checked
//! `platform.admin.view`; buttons for actions the admin may not run are left out (the action checks
//! again, so hiding is never the boundary).

use std::collections::BTreeMap;

use bui::{
    Action, Autocapitalise, Component, DateStyle, DisplayValue, Icon, Keyboard, Presentation,
    Screen, Tone, build::*,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use super::{
    APP, AdminError, Ctx,
    actions::{self, key, person_key},
    repo,
};

const SEARCH_FORM: &str = "search";
const INVITE_FORM: &str = "invite";
const NOT_SIGNED_IN: &str = "Not signed in yet";

/// Builds the screen for `path`, or 404.
pub async fn build(
    ctx: &Ctx<'_>,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, AdminError> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["admin"] => overview(ctx).await,
        ["admin", "people"] => people(ctx, query.get("q").map_or("", |q| q.trim())).await,
        ["admin", "people", "invite"] => invite_sheet(ctx),
        ["admin", "people", id] => person(ctx, uuid(id)?).await,
        ["admin", "people", id, "grant"] => grant_sheet(ctx, uuid(id)?).await,
        ["admin", "roles"] => roles(ctx).await,
        ["admin", "sign-ins"] => sign_ins(ctx).await,
        ["admin", "bus", ..] => bus_screen(ctx, path, query).await,
        _ => Err(AdminError::NotFound),
    }
}

fn uuid(s: &str) -> Result<Uuid, AdminError> {
    s.parse().map_err(|_| AdminError::NotFound)
}

fn when(t: OffsetDateTime, style: DateStyle) -> DisplayValue {
    DisplayValue::datetime(t.format(&Rfc3339).unwrap_or_default(), style)
}

fn can(ctx: &Ctx<'_>, action_id: &str) -> bool {
    ctx.admin
        .can(&bui_server::permissions::for_action(APP, action_id))
}

fn person_row(p: &repo::Person) -> bui::Row {
    let mut r = row(p.name.clone().unwrap_or_else(|| p.email.clone()))
        .icon(Icon::User)
        .action(Action::navigate(format!("/admin/people/{}", p.id)));
    if p.name.is_some() {
        r = r.subtitle(p.email.clone());
    }
    if p.status == "suspended" {
        r = r.badge(badge("Suspended", Tone::Danger));
    } else if p.first_sign_in_at.is_none() {
        r = r.badge(badge(NOT_SIGNED_IN, Tone::Neutral));
    } else if let Some(at) = p.last_sign_in_at {
        r = r.trailing_value(when(at, DateStyle::Relative));
    }
    r
}

async fn overview(ctx: &Ctx<'_>) -> Result<Screen, AdminError> {
    let recent = ctx.config().limits.admin_recent;
    let c = repo::counts(ctx.db()).await?;
    let audit = repo::audit(ctx.db(), None, recent).await?;
    let mut apps: Vec<_> = ctx
        .config()
        .apps
        .iter()
        .filter(|(id, _)| *id != APP)
        .collect();
    apps.sort_by_key(|(_, a)| a.name.to_lowercase());
    let numbers = key_value([
        ("People".to_owned(), DisplayValue::number(c.people)),
        (
            "Signed in this week".to_owned(),
            DisplayValue::number(c.active_week),
        ),
        ("Suspended".to_owned(), DisplayValue::number(c.suspended)),
        (
            "Live sessions".to_owned(),
            DisplayValue::number(c.live_sessions),
        ),
        (
            NOT_SIGNED_IN.to_owned(),
            DisplayValue::number(c.never_signed_in),
        ),
    ]);
    let app_rows = apps
        .into_iter()
        .map(|(id, a)| {
            row(a.name.clone())
                .icon(Icon::Grid)
                .subtitle(format!("{} · {id}", a.path_prefix))
        })
        .collect();
    Ok(Screen::root("platform_admin", "/admin")
        .title("Platform")
        .refresh_on([key()])
        .refresh_on_appear()
        .body(ui![
            section("People", ui![numbers]),
            group(ui![list(vec![
                row("People")
                    .icon(Icon::User)
                    .subtitle("Search, suspend, roles")
                    .action(Action::navigate("/admin/people")),
                row("Roles")
                    .icon(Icon::Lock)
                    .subtitle("What each role allows, and who has it")
                    .action(Action::navigate("/admin/roles")),
                row("Sign-ins")
                    .icon(Icon::SignIn)
                    .subtitle("Every sign-in, newest first")
                    .action(Action::navigate("/admin/sign-ins")),
                row("Bus")
                    .icon(Icon::Refresh)
                    .subtitle("Events about people, and their deliveries to other services")
                    .action(Action::navigate(bus::admin::ROUTE)),
            ])]),
            section("Apps", ui![list(app_rows)]),
            caption("An app joins the admin site when it is registered with the identity service and serves an admin section."),
            section("Recent admin actions", ui![audit_list(&audit, "No admin actions yet")]),
        ]))
}

fn audit_list(entries: &[repo::AuditEntry], empty: &str) -> Component {
    if entries.is_empty() {
        return caption(empty).into();
    }
    list(
        entries
            .iter()
            .map(|e| {
                let what = if e.detail.is_empty() {
                    e.action.replace('.', " ")
                } else {
                    format!("{} · {}", e.action.replace('.', " "), e.detail)
                };
                row(what)
                    .icon(Icon::History)
                    .subtitle(format!("{} → {}", e.actor_email, e.subject_email))
                    .trailing_value(when(e.at, DateStyle::Relative))
            })
            .collect(),
    )
    .into()
}

async fn people(ctx: &Ctx<'_>, q: &str) -> Result<Screen, AdminError> {
    let config = ctx.config();
    if q.chars().count() > config.limits.admin_search_max {
        return Err(AdminError::NotFound);
    }
    let size = config.limits.admin_page_size;
    let rows = repo::people(ctx.db(), q, size).await?;
    let shown = i64::try_from(rows.len()).unwrap_or(i64::MAX);
    let route = if q.is_empty() {
        "/admin/people".to_owned()
    } else {
        format!("/admin/people?q={}", actions::encode_query(q))
    };
    let search = form(
        SEARCH_FORM,
        ui![text_field("q", "Email or name")
            .value(q)
            .keyboard(Keyboard::Email)
            .autocapitalise(Autocapitalise::None)
            .max_len(u32::try_from(config.limits.admin_search_max).unwrap_or(u32::MAX))],
    )
    .on_submit(Action::submit(actions::SEARCH));
    let results: Component = if rows.is_empty() {
        empty_state(if q.is_empty() {
            "Nobody yet"
        } else {
            "Nobody found"
        })
        .icon(Icon::Search)
        .message("People appear here after their first sign-in, or when someone adds them.")
        .into()
    } else {
        list(rows.iter().map(person_row).collect()).into()
    };
    let mut body = ui![
        search,
        button("Search", Action::submit_form(actions::SEARCH, SEARCH_FORM)).icon(Icon::Search),
    ];
    if can(ctx, actions::INVITE) {
        body.push(
            button(
                "Add someone",
                Action::navigate_as("/admin/people/invite", Presentation::Sheet),
            )
            .icon(Icon::Add)
            .into(),
        );
    }
    body.push(results);
    if shown >= size {
        body.push(
            caption(format!(
                "The newest {size} matches. Search to narrow them down."
            ))
            .into(),
        );
    }
    Ok(Screen::push("platform_admin_people", route)
        .title("People")
        .refresh_on([key()])
        .body(body))
}

async fn person(ctx: &Ctx<'_>, id: Uuid) -> Result<Screen, AdminError> {
    let config = ctx.config();
    let recent = config.limits.admin_recent;
    let p = repo::person(ctx.db(), id)
        .await?
        .ok_or(AdminError::NotFound)?;
    let events = repo::sign_ins(ctx.db(), Some(id), recent).await?;
    let audit = repo::audit(ctx.db(), Some(id), recent).await?;
    let manage = ctx.admin.may_manage(config, id, &p.roles);
    let suspended = p.status == "suspended";
    let never_signed_in = p.first_sign_in_at.is_none();

    let mut facts = vec![
        ("Email".to_owned(), DisplayValue::text(p.email.clone())),
        (
            "Status".to_owned(),
            DisplayValue::text(match (suspended, never_signed_in) {
                (true, _) => "Suspended",
                (false, true) => NOT_SIGNED_IN,
                (false, false) => "Active",
            }),
        ),
        ("Joined".to_owned(), when(p.created_at, DateStyle::Date)),
        (
            "Live sessions".to_owned(),
            DisplayValue::number(p.live_sessions),
        ),
    ];
    match p.origin.as_str() {
        "invited" => facts.push((
            "Added".to_owned(),
            DisplayValue::text("Invited before signing in"),
        )),
        "imported" => facts.push((
            "Added".to_owned(),
            DisplayValue::text("Imported before signing in"),
        )),
        _ => {}
    }
    if let Some(at) = p.first_sign_in_at
        && p.origin != "sign_in"
    {
        facts.push(("First sign-in".to_owned(), when(at, DateStyle::DateTime)));
    }
    if let Some(at) = p.last_sign_in_at {
        facts.push(("Last sign-in".to_owned(), when(at, DateStyle::DateTime)));
    }
    let mut head = avatar(p.name.clone().unwrap_or_else(|| p.email.clone()));
    if let Some(url) = &p.picture_url
        && url.starts_with("https://")
    {
        head = head.url(url.clone());
    }

    let role_rows: Vec<bui::Row> = p
        .roles
        .iter()
        .map(|r| {
            let described = config.roles.get(r);
            let mut row = row(r.clone())
                .icon(Icon::Lock)
                .subtitle(described.map_or_else(
                    || "No longer defined: grants nothing.".to_owned(),
                    |d| d.description.clone(),
                ));
            if config.default_roles.contains(r) {
                row = row.badge(badge("Everyone", Tone::Neutral));
            }
            row
        })
        .collect();
    let revocable: Vec<&String> = p
        .roles
        .iter()
        .filter(|r| manage && can(ctx, actions::REVOKE) && ctx.admin.may_assign(config, r))
        .collect();

    let mut body = ui![
        hstack(ui![head]),
        key_value(facts),
        section(
            "Roles",
            ui![if role_rows.is_empty() {
                Component::from(caption(
                    "No roles: this person can sign in and nothing more.",
                ))
            } else {
                list(role_rows).into()
            }]
        ),
    ];
    let mut buttons: Vec<Component> = Vec::new();
    if manage && can(ctx, actions::GRANT) {
        buttons.push(
            button(
                "Grant a role",
                Action::navigate_as(format!("/admin/people/{id}/grant"), Presentation::Sheet),
            )
            .icon(Icon::Add)
            .into(),
        );
    }
    for r in revocable {
        buttons.push(
            button(
                format!("Revoke {r}"),
                Action::call(actions::REVOKE)
                    .param("id", id.to_string())
                    .param("role", r.clone()),
            )
            .icon(Icon::Close)
            .confirm(
                confirm(format!("Revoke {r}?"), "Revoke", "Cancel")
                    .message("Apps see the change within seconds.")
                    .destructive(),
            )
            .into(),
        );
    }
    if !buttons.is_empty() {
        body.push(vstack(buttons).into());
    }

    let mut account: Vec<Component> = Vec::new();
    if manage && can(ctx, actions::SIGN_OUT) && p.live_sessions > 0 {
        account.push(
            button(
                "Sign out everywhere",
                Action::call(actions::SIGN_OUT).param("id", id.to_string()),
            )
            .icon(Icon::SignOut)
            .confirm(
                confirm("Sign out everywhere?", "Sign out", "Cancel")
                    .message("Every session on every device ends; they can sign in again."),
            )
            .into(),
        );
    }
    if manage && suspended && can(ctx, actions::RESTORE) {
        account.push(
            button(
                "Restore",
                Action::call(actions::RESTORE).param("id", id.to_string()),
            )
            .icon(Icon::Undo)
            .into(),
        );
    } else if manage && !suspended && can(ctx, actions::SUSPEND) {
        account.push(
            button(
                "Suspend",
                Action::call(actions::SUSPEND).param("id", id.to_string()),
            )
            .icon(Icon::Lock)
            .destructive()
            .confirm(
                confirm("Suspend this account?", "Suspend", "Cancel")
                    .message("They are signed out of every app and cannot sign in until restored.")
                    .destructive(),
            )
            .into(),
        );
    }
    if manage && never_signed_in && can(ctx, actions::ERASE) {
        account.push(
            button(
                "Erase",
                Action::call(actions::ERASE).param("id", id.to_string()),
            )
            .icon(Icon::Delete)
            .destructive()
            .confirm(
                confirm("Erase this person?", "Erase", "Cancel")
                    .message("They never signed in. Their account is deleted and every app is told to forget them. This cannot be undone.")
                    .destructive(),
            )
            .into(),
        );
    }
    if !account.is_empty() {
        body.push(section("Account", account).into());
    } else if !manage {
        body.push(
            caption("This account is yours or has more access than you do: change it with the identity command.")
                .into(),
        );
    }
    body.push(section("Recent sign-ins", ui![sign_in_list(&events, false)]).into());
    body.push(section("Admin actions", ui![audit_list(&audit, "None yet")]).into());

    Ok(
        Screen::push("platform_admin_person", format!("/admin/people/{id}"))
            .title(p.name.clone().unwrap_or_else(|| p.email.clone()))
            .refresh_on([key(), person_key(id)])
            .body(body),
    )
}

/// The Invite sheet: an email and an optional name (ADR-0031).
fn invite_sheet(ctx: &Ctx<'_>) -> Result<Screen, AdminError> {
    if !can(ctx, actions::INVITE) {
        return Err(AdminError::Forbidden);
    }
    let limits = &ctx.config().limits;
    let cap = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Ok(Screen::sheet("platform_admin_invite", "/admin/people/invite")
        .title("Add someone")
        .body(ui![
            form(
                INVITE_FORM,
                ui![
                    text_field("email", "Email")
                        .keyboard(Keyboard::Email)
                        .autocapitalise(Autocapitalise::None)
                        .max_len(cap(limits.email_max))
                        .required(),
                    text_field("name", "Name (optional)").max_len(cap(limits.name_max)),
                ]
            )
            .on_submit(Action::submit(actions::INVITE)),
            caption("They get an account now, without signing in, so messages and anything apps record can reach them. When they sign in with this email, it becomes theirs and they see everything sent to them. Nothing is sent from here."),
        ])
        .footer(ui![button(
            "Add",
            Action::submit_form(actions::INVITE, INVITE_FORM)
        )
        .primary()]))
}

/// The bus's own screens (`bus::admin`, bus/docs/bus.md §4) under `/admin/bus`.
async fn bus_screen(
    ctx: &Ctx<'_>,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, AdminError> {
    let db = ctx.db();
    let page = usize::try_from(ctx.config().limits.admin_page_size).unwrap_or(100);
    let get = |k: &str| query.get(k).cloned();
    let rest = path.trim_start_matches(bus::admin::ROUTE).trim_matches('/');
    let segments: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('/').collect()
    };
    let screen = match segments.as_slice() {
        [] => Some(bus::admin::overview(db, page).await),
        ["messages"] => {
            let f = bus::admin::message_filter(get).ok_or(AdminError::NotFound)?;
            Some(bus::admin::messages(db, &f, page).await)
        }
        ["messages", id] => bus::admin::message(db, uuid(id)?).await.transpose(),
        ["deliveries"] => {
            let f = bus::admin::delivery_filter(get).ok_or(AdminError::NotFound)?;
            Some(bus::admin::deliveries(db, &f, page).await)
        }
        ["deliveries", id] => {
            bus::admin::delivery(db, id.parse().map_err(|_| AdminError::NotFound)?)
                .await
                .transpose()
        }
        ["timeline", id] => Some(bus::admin::timeline(db, uuid(id)?, page * 4).await),
        ["schedules"] => Some(bus::admin::schedules(db).await),
        ["schedules", name] => bus::admin::schedule(db, name).await.transpose(),
        ["log"] => {
            let before = match query.get("before") {
                Some(b) => Some(b.parse::<i64>().map_err(|_| AdminError::NotFound)?),
                None => None,
            };
            Some(bus::admin::log(db, before, page).await)
        }
        _ => None,
    };
    screen
        .ok_or(AdminError::NotFound)?
        .map_err(|e| AdminError::Internal(e.into()))
}

async fn grant_sheet(ctx: &Ctx<'_>, id: Uuid) -> Result<Screen, AdminError> {
    let config = ctx.config();
    let p = repo::person(ctx.db(), id)
        .await?
        .ok_or(AdminError::NotFound)?;
    if !ctx.admin.may_manage(config, id, &p.roles) || !can(ctx, actions::GRANT) {
        return Err(AdminError::Forbidden);
    }
    let options: Vec<_> = config
        .roles
        .iter()
        .filter(|(name, _)| !p.roles.contains(name) && ctx.admin.may_assign(config, name))
        .map(|(name, r)| option(name.clone(), name.clone()).detail(r.description.clone()))
        .collect();
    let route = format!("/admin/people/{id}/grant");
    if options.is_empty() {
        return Ok(Screen::sheet("platform_admin_grant", route)
            .title("Grant a role")
            .body(ui![empty_state("No role to grant")
                .icon(Icon::Lock)
                .message("They have every role within your access.")]));
    }
    Ok(Screen::sheet("platform_admin_grant", route)
        .title("Grant a role")
        .body(ui![
            form(
                "grant",
                ui![
                    hidden("id", id.to_string()),
                    choice("role", "Role", options).required()
                ]
            )
            .on_submit(Action::submit(actions::GRANT)),
            caption(format!("To {}. Apps see it within seconds.", p.email)),
        ])
        .footer(ui![button(
            "Grant",
            Action::submit_form(actions::GRANT, "grant")
        )
        .primary()]))
}

async fn roles(ctx: &Ctx<'_>) -> Result<Screen, AdminError> {
    let config = ctx.config();
    let counts: BTreeMap<String, i64> = repo::role_counts(ctx.db())
        .await?
        .into_iter()
        .map(|r| (r.role, r.holders))
        .collect();
    let rows = config
        .roles
        .iter()
        .map(|(name, r)| {
            let mut row = row(name.clone())
                .icon(Icon::Lock)
                .subtitle(format!("{} — {}", r.description, r.permissions.join(", ")))
                .trailing_text(match counts.get(name).copied().unwrap_or(0) {
                    1 => "1 person".to_owned(),
                    n => format!("{n} people"),
                });
            if config.default_roles.contains(name) {
                row = row.badge(badge("Everyone", Tone::Neutral));
            }
            row
        })
        .collect();
    Ok(Screen::push("platform_admin_roles", "/admin/roles")
        .title("Roles")
        .refresh_on([key()])
        .body(ui![
            list(rows),
            caption("Roles are defined in the identity service's configuration and change with a deploy; people get them here or with `identity grant`."),
        ]))
}

async fn sign_ins(ctx: &Ctx<'_>) -> Result<Screen, AdminError> {
    let events = repo::sign_ins(ctx.db(), None, ctx.config().limits.admin_page_size).await?;
    Ok(Screen::push("platform_admin_sign_ins", "/admin/sign-ins")
        .title("Sign-ins")
        .refresh_on_appear()
        .body(ui![sign_in_list(&events, true)]))
}

fn sign_in_list(events: &[repo::SignIn], who: bool) -> Component {
    if events.is_empty() {
        return caption("No sign-ins yet.").into();
    }
    list(
        events
            .iter()
            .map(|e| {
                let title = if who {
                    e.email.clone().unwrap_or_else(|| "Unknown".to_owned())
                } else {
                    e.app_id.clone()
                };
                let mut detail = format!("{} · {}", e.app_id, e.provider);
                if let Some(ip) = &e.ip {
                    detail.push_str(&format!(" · {ip}"));
                }
                let mut r = row(title)
                    .icon(Icon::SignIn)
                    .subtitle(detail)
                    .trailing_value(when(e.at, DateStyle::DateTime));
                if e.outcome != "success" {
                    r = r.badge(badge(e.outcome.clone(), Tone::Warning));
                }
                r
            })
            .collect(),
    )
    .into()
}
