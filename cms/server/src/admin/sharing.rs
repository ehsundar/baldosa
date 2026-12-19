//! Who may read a page (cms/docs/shared-pages-and-print.md §1.4): its visibility and the people it is
//! shared with. Both are live settings: no draft version, no publish. Each action needs
//! `cms.<action id>` ([`crate::ui`] checks it), runs in one transaction, records an audit entry and
//! publishes a page event.
//!
//! | Action | Params | Does |
//! |---|---|---|
//! | `admin.page.settings` | `id`, `visibility` | Public or restricted; `cms.page.updated` |
//! | `admin.share.add` | `id`, `email` | Finds or creates the person (identity), shares the page; `cms.page.shared` |
//! | `admin.share.remove` | `id`, `user_id` | Stops sharing; `cms.page.updated` |

use bui::{Action, ActionResult, Key, Params, Presentation, Tone};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{id, key, text};
use crate::{
    config::ContentLimits,
    content::{Kind, Visibility, events, render::page_key, repo},
    error::{ActionError, ApiError, invalid},
    identity::IdentityError,
    ui::Ctx,
};

pub const ACTIONS: [&str; 3] = [
    "admin.page.settings",
    "admin.share.add",
    "admin.share.remove",
];

fn blog_key() -> Key {
    Key("blog".to_owned())
}

pub async fn run(ctx: &Ctx, action_id: &str, p: &Params) -> Result<ActionResult, ActionError> {
    match action_id {
        "admin.page.settings" => settings(ctx, p).await,
        "admin.share.add" => add(ctx, p).await,
        "admin.share.remove" => remove(ctx, p).await,
        _ => Err(ApiError::NotFound.into()),
    }
}

/// Publishes a page event about the locked page, with `extra` fields.
async fn event(
    ctx: &Ctx,
    c: &mut PgConnection,
    topic: &str,
    page: Uuid,
    locked: &repo::Locked,
    by: Uuid,
    extra: Map<String, Value>,
) -> Result<(), ActionError> {
    let facts = events::PageFacts {
        id: page,
        space: &locked.space_id,
        path: &locked.path,
        kind: &locked.kind,
        title: &locked.title,
    };
    events::publish_with(c, &ctx.state.publisher, topic, &facts, by, None, extra)
        .await
        .map_err(|e| ActionError::Api(ApiError::Internal(e.into())))
}

fn extra(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

async fn settings(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    let page = id(p, "id")?;
    let visibility = Visibility::parse(&text(p, "visibility")?)
        .ok_or_else(|| invalid("visibility", "Pick who may read it."))?;
    let mut tx = ctx.db().begin().await?;
    let locked = repo::lock(&mut tx, page).await?.ok_or(ApiError::NotFound)?;
    if visibility == Visibility::Restricted && Kind::parse(&locked.kind) == Some(Kind::Fragment) {
        return Err(invalid(
            "visibility",
            "Fragments are shown inside other pages: restrict the page that shows it instead.",
        ));
    }
    if repo::set_visibility(&mut tx, page, visibility.as_str(), user).await? {
        repo::audit(
            &mut tx,
            Some(user),
            "page.settings",
            Some(page),
            &format!(
                "Made {}/{} {}",
                locked.space_id,
                locked.path,
                visibility.as_str()
            ),
        )
        .await?;
        event(
            ctx,
            &mut tx,
            events::UPDATED,
            page,
            &locked,
            user,
            extra(json!({ "visibility": visibility.as_str() })),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(ActionResult::ok()
        .toast("Saved", Tone::Positive)
        .invalidate([key(), page_key(page), blog_key()])
        .then(Action::dismiss()))
}

/// An email as typed, checked loosely (identity checks it properly) and lower-cased.
fn email(limits: &ContentLimits, p: &Params) -> Result<String, ActionError> {
    let e = text(p, "email")?.trim().to_lowercase();
    let max = limits.email_chars;
    if e.is_empty() {
        return Err(invalid("email", "Type their email."));
    }
    if e.chars().count() > max {
        return Err(invalid("email", format!("Use at most {max} characters.")));
    }
    match e.split_once('@') {
        Some((local, domain))
            if !local.is_empty()
                && domain.contains('.')
                && !domain.contains('@')
                && !e.chars().any(char::is_whitespace) => {}
        _ => return Err(invalid("email", "That is not an email address.")),
    }
    Ok(e)
}

async fn add(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let viewer = ctx.signed_in()?;
    let user = viewer.user_id;
    let page = id(p, "id")?;
    let email = email(&ctx.config().limits.content, p)?;
    // Before the transaction: identity may take a while, and the page is checked again below.
    repo::page(ctx.db(), page)
        .await?
        .ok_or(ApiError::NotFound)?;
    let person = match ctx.state.identity.person(&email, user).await {
        Ok(id) => id,
        Err(IdentityError::InvalidEmail) => {
            return Err(invalid(
                "email",
                "That is not an email address people sign in with.",
            ));
        }
        Err(IdentityError::Off) => {
            return Err(ActionError::Business {
                code: "sharing_off",
                text: "Sharing is switched off on this server (no identity secret is configured)."
                    .into(),
            });
        }
        Err(IdentityError::OverCap) => {
            return Err(ActionError::Business {
                code: "over_cap",
                text: "Too many new people were added today. Try again tomorrow.".into(),
            });
        }
        Err(IdentityError::Unavailable(e)) => {
            tracing::warn!(error = %e, "identity could not find or create a person to share with");
            return Err(ActionError::Business {
                code: "identity_unavailable",
                text: "The sign-in service did not answer. Try again shortly.".into(),
            });
        }
    };
    let mut tx = ctx.db().begin().await?;
    let locked = repo::lock(&mut tx, page).await?.ok_or(ApiError::NotFound)?;
    let cap = ctx.config().limits.content.shares_per_page;
    let added = if repo::is_shared(ctx.db(), page, person).await? {
        false
    } else {
        if repo::share_count(&mut tx, page).await? >= cap {
            return Err(invalid(
                "email",
                format!("A page may be shared with at most {cap} people."),
            ));
        }
        repo::add_share(&mut tx, page, person, &email, user).await?
    };
    if added {
        repo::audit(
            &mut tx,
            Some(user),
            "share.add",
            Some(page),
            &format!("Shared {}/{} with {email}", locked.space_id, locked.path),
        )
        .await?;
        let space = repo::space(ctx.db(), &locked.space_id)
            .await?
            .ok_or(ApiError::NotFound)?;
        event(
            ctx,
            &mut tx,
            events::SHARED,
            page,
            &locked,
            user,
            extra(json!({
                "url": space.url_of(ctx.config(), &locked.path),
                "published": locked.published_revision_id.is_some(),
                "visibility": locked.visibility,
                "user_id": person,
                "email": email,
                "shared_by": user,
                "shared_by_name": viewer.name,
            })),
        )
        .await?;
    }
    tx.commit().await?;
    let toast = if added {
        format!("Shared with {email}")
    } else {
        format!("Already shared with {email}")
    };
    Ok(ActionResult::ok()
        .toast(toast, Tone::Positive)
        .invalidate([key(), page_key(page)])
        .then(Action::navigate_as(
            format!("/admin/pages/{page}/people"),
            Presentation::Replace,
        )))
}

async fn remove(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let user = ctx.signed_in()?.user_id;
    let page = id(p, "id")?;
    let person = id(p, "user_id")?;
    let mut tx = ctx.db().begin().await?;
    let locked = repo::lock(&mut tx, page).await?.ok_or(ApiError::NotFound)?;
    if let Some(email) = repo::remove_share(&mut tx, page, person).await? {
        repo::audit(
            &mut tx,
            Some(user),
            "share.remove",
            Some(page),
            &format!(
                "Stopped sharing {}/{} with {email}",
                locked.space_id, locked.path
            ),
        )
        .await?;
        event(
            ctx,
            &mut tx,
            events::UPDATED,
            page,
            &locked,
            user,
            extra(json!({ "visibility": locked.visibility, "removed_user_id": person })),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(ActionResult::ok()
        .toast("Removed", Tone::Neutral)
        .invalidate([key(), page_key(page)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bui::FormValue;

    #[test]
    fn emails_are_checked_loosely_and_lower_cased() {
        let config = crate::config::Config::defaults().unwrap();
        let check = |e: &str| {
            let mut p = Params::new();
            p.insert("email".into(), FormValue::Text(e.into()));
            email(&config.limits.content, &p)
        };
        assert_eq!(check("  Ana@Example.COM ").unwrap(), "ana@example.com");
        for bad in [
            "",
            "ana",
            "ana@",
            "@example.com",
            "ana@example",
            "a b@example.com",
            "a@b@c.com",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }
}
