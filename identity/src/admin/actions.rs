//! The Platform section's actions. [`super::action`] checks `platform.<action id>` first; each action
//! here then checks the person and role rules ([`super::Admin::may_manage`],
//! [`super::Admin::may_assign`]), runs in one transaction with an `admin_audit` row, and drops the
//! person from the gateway's cache so the change applies at once.

use bui::{Action, ActionResult, FormValue, Key, Params, Presentation, Tone};
use uuid::Uuid;

use super::{AdminError, Ctx, repo};

pub const SEARCH: &str = "admin.people.search";
pub const SUSPEND: &str = "admin.person.suspend";
pub const RESTORE: &str = "admin.person.restore";
pub const SIGN_OUT: &str = "admin.person.sign_out";
pub const GRANT: &str = "admin.role.grant";
pub const REVOKE: &str = "admin.role.revoke";

const ACTIONS: [&str; 6] = [SEARCH, SUSPEND, RESTORE, SIGN_OUT, GRANT, REVOKE];

pub fn exists(action_id: &str) -> bool {
    ACTIONS.contains(&action_id)
}

/// Every Platform screen refreshes on this.
pub fn key() -> Key {
    Key("platform_admin".to_owned())
}

/// One person's screen.
pub fn person_key(id: Uuid) -> Key {
    Key(format!("platform_admin:{id}"))
}

fn text(p: &Params, name: &str) -> String {
    match p.get(name) {
        Some(FormValue::Text(s)) => s.trim().to_owned(),
        _ => String::new(),
    }
}

fn refused(text: &str) -> ActionResult {
    ActionResult::error("forbidden", text)
}

const OUT_OF_REACH: &str =
    "You can't change this account: it is yours, or it has more access than you do.";

pub async fn run(ctx: &Ctx<'_>, action_id: &str, p: &Params) -> Result<ActionResult, AdminError> {
    if action_id == SEARCH {
        return Ok(search(ctx, p));
    }
    let id: Uuid = text(p, "id").parse().map_err(|_| AdminError::NotFound)?;
    let person = repo::person(ctx.db(), id)
        .await?
        .ok_or(AdminError::NotFound)?;
    let config = ctx.config();
    let admin = &ctx.admin;
    if !admin.may_manage(config, id, &person.roles) {
        return Ok(refused(OUT_OF_REACH));
    }
    let role = text(p, "role");
    if matches!(action_id, GRANT | REVOKE) {
        if action_id == GRANT && !config.roles.contains_key(&role) {
            return Ok(ActionResult::invalid(
                [("role".to_owned(), "Choose a role.".to_owned())],
                "Please check the highlighted field.",
            ));
        }
        if !admin.may_assign(config, &role) {
            return Ok(refused(
                "You can only grant or revoke roles within your own access.",
            ));
        }
    }

    let mut tx = ctx.db().begin().await?;
    let (done, what, toast) = match action_id {
        SUSPEND => {
            let changed = repo::set_status(&mut tx, id, "suspended").await?;
            let ended = crate::repo::revoke_all(&mut tx, id).await?;
            (changed, format!("ended {ended} sessions"), "Suspended")
        }
        RESTORE => (
            repo::set_status(&mut tx, id, "active").await?,
            String::new(),
            "Restored",
        ),
        SIGN_OUT => {
            let ended = crate::repo::revoke_all(&mut tx, id).await?;
            (
                ended > 0,
                format!("ended {ended} sessions"),
                "Signed out everywhere",
            )
        }
        GRANT => (
            repo::grant(&mut tx, id, &role, &admin.user_id.to_string()).await?,
            role.clone(),
            "Role granted",
        ),
        REVOKE => (
            repo::revoke(&mut tx, id, &role).await?,
            role.clone(),
            "Role revoked",
        ),
        _ => return Err(AdminError::NotFound),
    };
    if done {
        repo::record(
            &mut tx,
            &repo::NewAudit {
                actor_id: admin.user_id,
                actor_email: &admin.email,
                action: action_id.strip_prefix("admin.").unwrap_or(action_id),
                subject_id: id,
                subject_email: &person.email,
                detail: &what,
            },
        )
        .await?;
    }
    tx.commit().await?;
    ctx.state.cache.evict_user(id);
    let mut result = ActionResult::ok()
        .toast(
            if done { toast } else { "Nothing to change" },
            if done { Tone::Positive } else { Tone::Neutral },
        )
        .invalidate([key(), person_key(id)]);
    if action_id == GRANT {
        result = result.then(Action::dismiss());
    }
    Ok(result)
}

/// Opens the people list for the query (the search form's submit).
fn search(ctx: &Ctx<'_>, p: &Params) -> ActionResult {
    let q = text(p, "q");
    if q.chars().count() > ctx.config().limits.admin_search_max {
        return ActionResult::invalid(
            [("q".to_owned(), "That is longer than any email.".to_owned())],
            "Please check the highlighted field.",
        );
    }
    let route = if q.is_empty() {
        "/admin/people".to_owned()
    } else {
        format!("/admin/people?q={}", encode_query(&q))
    };
    ActionResult::ok().then(Action::navigate_as(route, Presentation::Replace))
}

/// Percent-encodes a query value (unreserved characters and `@` stay).
pub fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'@') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn queries_are_encoded() {
        assert_eq!(super::encode_query("ana p@x.io&y"), "ana%20p@x.io%26y");
        assert_eq!(super::encode_query("ñ"), "%C3%B1");
    }
}
