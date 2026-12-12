//! `/admin/users?q=…` (search) and `/admin/users/{id}` (details and passes, grant coins, suspend /
//! reactivate, history).

use baldosa_core::passes::day_count;
use bui::{Screen, build::*};
use futures::future::BoxFuture;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    passes::{self, PassBalance},
    repo::{
        ledger::{self, HistoryRow},
        users::{self, Role, UserSummary},
    },
    ui::{
        RouteParams, UiCtx,
        screens::{cursor, rfc3339, sign_in::encode_query, split_page, wallet::history_list},
    },
};

use super::{area_key, item_key, uuid_param};

pub const SEARCH_FORM: &str = "search";
pub const QUERY: &str = "q";
pub const GRANT_FORM: &str = "grant";
pub const USER_ID: &str = "user_id";
pub const AMOUNT: &str = "amount";
pub const MEMO: &str = "memo";
pub const USERS_LIST: &str = "users";

/// The search form; `admin.user.search` checks submissions with it.
pub fn search_form(config: &Config, q: &str) -> Form {
    form(
        SEARCH_FORM,
        ui![text_field(QUERY, "Email or name")
            .value(q)
            .keyboard(Keyboard::Email)
            .autocapitalise(Autocapitalise::None)
            .max_len(config.limits.api.search_query_max)],
    )
    .on_submit(Action::submit("admin.user.search"))
}

/// Starting amount offered by the grant and voucher forms: one week's rent at the shortest duration.
pub fn suggested_amount(config: &Config, max: i64) -> i64 {
    let days = config.pricing.durations_days.first().copied().unwrap_or(1);
    config
        .pricing
        .coins_per_day
        .saturating_mul(i64::from(days))
        .clamp(1, max.max(1))
}

/// The grant form for `user`; `admin.grant` checks submissions with it.
pub fn grant_form(config: &Config, user: Uuid) -> Form {
    let max = config.limits.coins.admin_grant_max;
    form(
        GRANT_FORM,
        ui![
            hidden(USER_ID, user.to_string()),
            stepper(AMOUNT, "Coins", 1, max, suggested_amount(config, max)),
            text_field(MEMO, "Memo")
                .placeholder("Welcome, Ana!")
                .help("Shown in their wallet history.")
                .required()
                .max_len(config.limits.coins.memo_max),
        ],
    )
    .on_submit(Action::submit("admin.grant"))
}

fn users_route(q: &str, before: Option<Uuid>) -> String {
    let mut parts = Vec::new();
    if !q.is_empty() {
        parts.push(format!("q={}", encode_query(q)));
    }
    if let Some(b) = before {
        parts.push(format!("before={b}"));
    }
    if parts.is_empty() {
        "/admin/users".to_owned()
    } else {
        format!("/admin/users?{}", parts.join("&"))
    }
}

pub fn build_list<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let q = p.query(QUERY).unwrap_or_default().trim().to_owned();
        // The search form caps the query; a longer one in the URL is no page we offer (and would
        // only make the `ILIKE` scan dearer).
        if q.chars().count() > ctx.config().limits.api.search_query_max as usize {
            return Err(ApiError::NotFound);
        }
        let before = cursor::<Uuid>(p)?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let rows = users::search(&ctx.state.db, &q, before, page as i64 + 1).await?;
        let (rows, more) = split_page(rows, page);
        let next = more
            .then(|| rows.last().map(|u| users_route(&q, Some(u.id))))
            .flatten();
        Ok(list_screen(ctx.config(), &q, before, &rows, next))
    })
}

fn user_row(u: &UserSummary) -> Row {
    let r = row(u.display_name.clone())
        .icon(Icon::User)
        .subtitle(u.email.clone())
        .action(Action::navigate(format!("/admin/users/{}", u.id)));
    if !u.active {
        r.trailing(RowTrailing::Badge {
            text: "Suspended".into(),
            tone: Tone::Warning,
        })
    } else if u.role == Role::Admin {
        r.trailing(RowTrailing::Badge {
            text: "Admin".into(),
            tone: Tone::Info,
        })
    } else {
        r
    }
}

/// Search results (pure: snapshot-tested).
pub fn list_screen(
    config: &Config,
    q: &str,
    before: Option<Uuid>,
    rows: &[UserSummary],
    next: Option<String>,
) -> Screen {
    let mut l = list(rows.iter().map(user_row).collect())
        .id(USERS_LIST)
        .empty(
            empty_state("No users found")
                .icon(Icon::Search)
                .message("Members appear here after their first sign-in."),
        );
    if let Some(next) = next {
        l = l.next(next, 3);
    }
    Screen::push("admin_users", users_route(q, before))
        .title("Users")
        .refresh_on([area_key("users")])
        .body(ui![
            search_form(config, q),
            button(
                "Search",
                Action::submit_form("admin.user.search", SEARCH_FORM)
            )
            .icon(Icon::Search),
            l,
        ])
}

pub fn build_detail<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "id")?;
        let before = cursor::<i64>(p)?;
        let db = &ctx.state.db;
        let user = users::summary(db, id).await?.ok_or(ApiError::NotFound)?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let (balance, rows) = match ledger::member_account(db, id).await? {
            Some((account, balance)) => (
                balance,
                ledger::history(db, account, before, page as i64 + 1).await?,
            ),
            None => (0, Vec::new()),
        };
        let (rows, more) = split_page(rows, page);
        let next = more
            .then(|| {
                rows.last()
                    .map(|r| format!("/admin/users/{id}?before={}", r.posting_id))
            })
            .flatten();
        // In `store` mode the balance is the platform wallet's; the history is Baldosa's own ledger
        // (everything before the migration).
        let balance = match &ctx.state.wallet {
            crate::wallet::Wallet::Local => balance,
            w @ crate::wallet::Wallet::Store(_) => {
                crate::wallet::balance(db, w, id).await.map_err(|e| {
                    tracing::warn!(error = %e, "wallet balance unavailable");
                    ApiError::Unavailable(
                        "The wallet can't be reached right now. Try again shortly.",
                    )
                })?
            }
        };
        let viewer = ctx.user()?.user_id;
        let held = passes::balances(db, id).await?;
        Ok(detail_screen(
            ctx.config(),
            &user,
            balance,
            &held,
            &rows,
            before,
            next,
            viewer == id,
        ))
    })
}

/// "2 tile passes of 30 days, 1 renewal pass of 7 days", or "None".
pub fn passes_summary(held: &[PassBalance]) -> String {
    if held.is_empty() {
        return "None".to_owned();
    }
    held.iter()
        .map(|b| format!("{} of {}", b.kind.count(b.available), day_count(b.days)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One user for admins (pure: snapshot-tested). `is_self` hides the suspend button; `held` are
/// their unused passes from the store.
#[allow(clippy::too_many_arguments)]
pub fn detail_screen(
    config: &Config,
    user: &UserSummary,
    balance: i64,
    held: &[PassBalance],
    rows: &[HistoryRow],
    before: Option<i64>,
    next: Option<String>,
    is_self: bool,
) -> Screen {
    let route = match before {
        Some(b) => format!("/admin/users/{}?before={b}", user.id),
        None => format!("/admin/users/{}", user.id),
    };
    let status = if user.active { "Active" } else { "Suspended" };
    let role = match user.role {
        Role::Admin => "Admin",
        Role::Member => "Member",
    };
    let mut account: Vec<Component> = Vec::new();
    if !is_self {
        let id = user.id.to_string();
        account.push(if user.active {
            button(
                "Suspend",
                Action::call("admin.user.suspend").param(USER_ID, id),
            )
            .destructive()
            .confirm(
                confirm(
                    format!("Suspend {}?", user.display_name),
                    "Suspend",
                    "Cancel",
                )
                .message(
                    "They are signed out everywhere, cannot sign in, and their tiles leave the wall.",
                )
                .destructive(),
            )
            .into()
        } else {
            button(
                "Reactivate",
                Action::call("admin.user.reactivate").param(USER_ID, id),
            )
            .confirm(
                confirm(
                    format!("Reactivate {}?", user.display_name),
                    "Reactivate",
                    "Cancel",
                )
                .message("They can sign in again and their tiles return to the wall."),
            )
            .into()
        });
    }
    let mut body = vec![
        key_value([
            ("Email".to_owned(), DisplayValue::text(user.email.clone())),
            ("Role".to_owned(), DisplayValue::text(role)),
            ("Status".to_owned(), DisplayValue::text(status)),
            (
                "Joined".to_owned(),
                DisplayValue::datetime(rfc3339(user.created_at), DateStyle::Date),
            ),
            ("Balance".to_owned(), DisplayValue::coins(balance)),
            (
                "Passes".to_owned(),
                DisplayValue::text(passes_summary(held)),
            ),
        ])
        .into(),
        section(
            "Grant coins",
            ui![
                grant_form(config, user.id),
                button("Grant", Action::submit_form("admin.grant", GRANT_FORM))
                    .primary()
                    .icon(Icon::Gift),
            ],
        )
        .footer(format!(
            "Up to {} coins per grant. Coins come from the mint and have no cash value.",
            config.limits.coins.admin_grant_max
        ))
        .into(),
    ];
    if !account.is_empty() {
        body.push(section("Account", account).into());
    }
    body.push(
        section(
            "History",
            ui![history_list(rows, next, "No coin movements yet.")],
        )
        .into(),
    );
    Screen::push("admin_user", route)
        .title(user.display_name.clone())
        .refresh_on([area_key("users"), item_key("users", user.id)])
        .body(body)
}
