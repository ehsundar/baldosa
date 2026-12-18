//! Finexito's section of the admin site (ADR-0024, finexito/docs/finexito.md §6): how the app is used,
//! never what anyone wrote. Screens under `/admin` need `finexito.admin.view` (401 signed out, 403
//! without it); there are no admin actions yet. A new admin screen gets its route here and its entry
//! in [`admin_section`].

use bui::{DateStyle, DisplayValue, Icon, Screen, build::*};

use crate::{error::ApiError, ui::Ctx};

/// Finexito's section: what the admin site's navigation offers.
pub fn admin_section() -> bui_server::admin::Section {
    bui_server::admin::Section::new(crate::auth::APP, "Finexito")
        .icon(Icon::Check)
        .entry("Overview", "/admin", Icon::Admin)
        .entry("People", "/admin/people", Icon::User)
}

/// Builds an admin screen, after checking the caller may see it.
pub async fn build(ctx: &Ctx, path: &str) -> Result<Screen, ApiError> {
    if !ctx
        .viewer
        .can(&bui_server::admin::view_permission(crate::auth::APP))
    {
        return Err(ApiError::Forbidden);
    }
    match path {
        "/admin" => overview(ctx).await,
        "/admin/people" => people(ctx).await,
        _ => Err(ApiError::NotFound),
    }
}

async fn overview(ctx: &Ctx) -> Result<Screen, ApiError> {
    let s = sqlx::query!(
        r#"SELECT
             (SELECT count(*) FROM users) AS "people!",
             (SELECT count(*) FROM users WHERE created_at > now() - interval '7 days') AS "new_people!",
             (SELECT count(*) FROM projects WHERE NOT is_inbox AND NOT is_archived) AS "projects!",
             (SELECT count(*) FROM tasks WHERE completed_at IS NULL) AS "open!",
             (SELECT count(*) FROM tasks WHERE completed_at IS NOT NULL) AS "done!",
             (SELECT count(*) FROM tasks WHERE created_at > now() - interval '7 days') AS "added_week!",
             (SELECT count(*) FROM tasks WHERE completed_at > now() - interval '7 days') AS "done_week!""#
    )
    .fetch_one(ctx.db())
    .await?;
    let kv = |items: &[(&str, i64)]| {
        key_value(
            items
                .iter()
                .map(|(k, v)| ((*k).to_owned(), DisplayValue::number(*v))),
        )
    };
    Ok(Screen::root("finexito_admin", "/admin")
        .title("Finexito")
        .refresh_on_appear()
        .body(ui![
            section(
                "People",
                ui![kv(&[
                    ("Everyone", s.people),
                    ("Joined this week", s.new_people)
                ])]
            ),
            section(
                "Tasks",
                ui![kv(&[
                    ("Open", s.open),
                    ("Completed", s.done),
                    ("Added this week", s.added_week),
                    ("Completed this week", s.done_week),
                    ("Projects", s.projects),
                ])]
            ),
            group(ui![list(vec![
                row("People")
                    .icon(Icon::User)
                    .subtitle("Who uses Finexito, newest first")
                    .action(Action::navigate("/admin/people")),
            ])]),
            caption("Counts only: admins never see what people wrote."),
        ]))
}

async fn people(ctx: &Ctx) -> Result<Screen, ApiError> {
    let shown = ctx.config().limits.admin.people_shown;
    let rows = sqlx::query!(
        r#"SELECT u.email,
                  to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') AS "joined!",
                  count(t.id) FILTER (WHERE t.completed_at IS NULL) AS "open!",
                  count(t.id) FILTER (WHERE t.completed_at IS NOT NULL) AS "done!"
             FROM users u LEFT JOIN tasks t ON t.user_id = u.id
            GROUP BY u.id
            ORDER BY u.created_at DESC, u.id
            LIMIT $1"#,
        shown
    )
    .fetch_all(ctx.db())
    .await?;
    let body = if rows.is_empty() {
        ui![empty_state("Nobody yet").icon(Icon::User)]
    } else {
        ui![
            list(
                rows.into_iter()
                    .map(|r| {
                        row(r.email)
                            .icon(Icon::User)
                            .subtitle(format!("{} open · {} completed", r.open, r.done))
                            .trailing_value(DisplayValue::datetime(r.joined, DateStyle::Date))
                    })
                    .collect()
            ),
            caption(format!("The newest {shown} people at most.")),
        ]
    };
    Ok(Screen::push("finexito_admin_people", "/admin/people")
        .title("People")
        .refresh_on_appear()
        .body(body))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_admin_section_is_well_formed() {
        super::admin_section().check().unwrap();
    }
}
