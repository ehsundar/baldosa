//! The admin screens (see [`super`] for the routes).

use std::collections::BTreeMap;

use bui::{Icon, Screen, Tone, build::*, ui};

use crate::{auth::ADMIN_VIEW, error::ApiError, ui::Ctx};

/// The screen at `path` (an `/admin/…` route).
pub async fn build(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    ctx.require(ADMIN_VIEW)?;
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["admin"] => overview(ctx).await,
        ["admin", "waiting"] => super::contact::waiting(ctx).await,
        ["admin", "contact"] => super::contact::contact_list(ctx).await,
        ["admin", "contact", id] => super::contact::detail(ctx, id).await,
        ["admin", "messages"] => super::messages::messages_list(ctx, query).await,
        ["admin", "messages", id] => super::messages::detail(ctx, id).await,
        ["admin", "outbox"] => super::messages::outbox(ctx, query).await,
        ["admin", "outbox", id] => super::messages::outbox_item(ctx, id).await,
        ["admin", "suppressions"] => super::suppressions::suppressions_list(ctx, query).await,
        ["admin", "suppressions", id] => super::suppressions::detail(ctx, id).await,
        ["admin", "campaigns"] => super::campaigns::campaigns_list(ctx, query).await,
        ["admin", "campaigns", "new"] => super::campaigns::compose(ctx, query).await,
        ["admin", "campaigns", id] => super::campaigns::detail(ctx, id).await,
        ["admin", "templates"] => super::templates::templates_list(ctx).await,
        ["admin", "templates", id] => super::templates::detail(ctx, id).await,
        ["admin", "templates", id, "copies", document, rev] => {
            super::templates::revision(ctx, id, document, rev).await
        }
        _ => Err(ApiError::NotFound),
    }
}

async fn overview(ctx: &Ctx) -> Result<Screen, ApiError> {
    let problems: Vec<_> = ctx
        .config()
        .problems()
        .iter()
        .map(|p| row(p.to_string()).icon(Icon::Warning))
        .collect();
    let statuses = crate::cms::statuses(ctx.db()).await?;
    let copy: Vec<_> = ctx
        .state
        .templates
        .all()
        .filter_map(|t| {
            let s = statuses.iter().find(|s| s.template == t.id);
            let why = match s {
                Some(s) if s.newest_refused => "Its newest copy was refused.",
                Some(s) if s.in_use.is_some() => return None,
                _ => "No valid copy: its messages wait.",
            };
            Some(
                row(t.id.clone())
                    .subtitle(why)
                    .icon(Icon::Warning)
                    .action(bui::Action::navigate(format!("/admin/templates/{}", t.id))),
            )
        })
        .collect();
    let counts = sqlx::query!(
        r#"SELECT 'messages ' || status AS "what!", count(*) AS "n!" FROM messages
            WHERE requested_at > now() - interval '1 day' GROUP BY status
           UNION ALL
           SELECT channel || ' ' || status, count(*) FROM dispatches
            WHERE queued_at > now() - interval '1 day' GROUP BY channel, status
           ORDER BY 1"#
    )
    .fetch_all(ctx.db())
    .await?;
    let day: Vec<_> = counts
        .into_iter()
        .map(|c| (c.what, bui::DisplayValue::text(c.n.to_string())))
        .collect();
    let mut body = Vec::new();
    if !problems.is_empty() {
        body.push(
            banner(
                Tone::Warning,
                "Parts of messaging are switched off by their configuration.",
            )
            .into(),
        );
    }
    body.push(
        section(
            "Configuration",
            ui![list(problems).empty(empty_state("Every part is configured").icon(Icon::Check))],
        )
        .into(),
    );
    body.push(if day.is_empty() {
        section("Last 24 hours", ui![caption("Nothing requested.")]).into()
    } else {
        section("Last 24 hours", ui![key_value(day)]).into()
    });
    body.push(
        section(
            "Copy",
            ui![list(copy).empty(empty_state("Every template has valid copy").icon(Icon::Check))],
        )
        .into(),
    );
    Ok(Screen::root("messaging_admin", "/admin")
        .title("Messaging")
        .refresh_on([super::key()])
        .body(body))
}
