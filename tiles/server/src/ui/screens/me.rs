//! `/me` ("You"), `/me/name` and `/me/delete` (`tiles/docs/api.md` §3.1, ADR-0070). The name, the picture and
//! the account itself belong to the platform (identity service); what is said about them here is Baldosa's.

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use time::OffsetDateTime;

use crate::{
    auth::SessionUser,
    config::Config,
    error::ApiError,
    repo::{listings, rentals},
    ui::{RouteParams, UiCtx, screens::COINS_ROUTE},
};

pub const HELP_ROUTE: &str = "/pages/help";
pub const RULES_ROUTE: &str = "/pages/help/rules";
pub const HOME_SCREEN_ROUTE: &str = "/pages/help/home-screen";
pub const NAME_ROUTE: &str = "/me/name";
pub const DELETE_ROUTE: &str = "/me/delete";

pub const NAME_FORM: &str = "name";
pub const NAME: &str = "name";

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let coins = balance(ctx, user).await;
        // The web app says so when it is on the home screen already.
        let installed = p.query("installed").is_some();
        Ok(screen(ctx.config(), user, coins, installed))
    })
}

/// `None` while the wallet cannot be read.
async fn balance(ctx: &UiCtx, user: &SessionUser) -> Option<i64> {
    match ctx.state.wallet.balance(user.user_id).await {
        Ok(coins) => Some(coins),
        Err(e) => {
            tracing::warn!(error = %e, "wallet balance unavailable");
            None
        }
    }
}

/// The screen for `user` (pure: snapshot-tested).
pub fn screen(config: &Config, user: &SessionUser, coins: Option<i64>, installed: bool) -> Screen {
    let place = |title: &str, icon, route: &str| -> Component {
        row(title).icon(icon).action(Action::navigate(route)).into()
    };
    let mut coin_row = row("Coins")
        .icon(Icon::Coin)
        .action(Action::navigate(COINS_ROUTE));
    if let Some(value) = coins {
        coin_row = coin_row.trailing_text(value.to_string());
    }
    let mut yours = vec![
        coin_row.into(),
        place("Messages", Icon::Inbox, "/inbox"),
        place("Emails", Icon::Mail, "/inbox/emails"),
    ];
    if !installed {
        yours.push(place(
            "Put Baldosa on your home screen",
            Icon::Grid,
            HOME_SCREEN_ROUTE,
        ));
    }
    let mut body = vec![
        Component::from(
            row(user.display_name.clone())
                .leading(RowLeading::Avatar {
                    name: user.display_name.clone(),
                    url: user.avatar_url.clone(),
                })
                .subtitle(user.email.clone()),
        ),
        button("Edit your name", Action::navigate(NAME_ROUTE))
            .icon(Icon::Edit)
            .into(),
        group(yours).into(),
        group(vec![
            place("Help", Icon::Info, HELP_ROUTE),
            place("Write to us", Icon::Edit, "/contact"),
            place("Rules and privacy", Icon::Lock, RULES_ROUTE),
        ])
        .into(),
    ];
    if user.is_admin() {
        body.push(group(vec![place("Admin", Icon::Admin, "/admin")]).into());
    }
    if user.is_admin() || config.dev_auth {
        body.push(
            section(
                "Tools",
                vec![place("Component gallery", Icon::Settings, "/dev/gallery")],
            )
            .into(),
        );
    }
    body.push(button("Sign out", Action::sign_out()).plain().into());
    body.push(
        button("Sign out everywhere", Action::call("session.revoke_all"))
            .plain()
            .confirm(
                confirm("Sign out everywhere?", "Sign out everywhere", "Cancel")
                    .message("Every device, including this one, will need to sign in again.")
                    .destructive(),
            )
            .into(),
    );

    Screen::push("me", "/me")
        .title("You")
        .refresh_on([Key::me()])
        .body(body)
}

/// The form of `/me/name`; `account.rename` checks submissions with it.
pub fn name_form(config: &Config, now: &str) -> Form {
    form(
        NAME_FORM,
        ui![text_field(NAME, "Your name")
            .value(now)
            .help("It stands under your pictures. The change takes a moment to show everywhere.")
            .required()
            .max_len(config.limits.text.name_max)],
    )
    .on_submit(Action::submit("account.rename"))
}

pub fn build_name<'a>(
    ctx: &'a UiCtx,
    _: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        Ok(Screen::sheet("me_name", NAME_ROUTE)
            .title("Edit your name")
            .body(ui![name_form(ctx.config(), &user.display_name)])
            .footer(ui![button(
                "Save",
                Action::submit_form("account.rename", NAME_FORM)
            )
            .primary()]))
    })
}

/// What somebody would lose with their account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Losses {
    pub tiles: usize,
    pub saved_pictures: bool,
    pub coins: Option<i64>,
}

pub fn build_delete<'a>(
    ctx: &'a UiCtx,
    _: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let (db, now) = (&ctx.state.db, OffsetDateTime::now_utc());
        let losses = Losses {
            tiles: rentals::live_of(db, user.user_id, now).await?.len(),
            saved_pictures: !listings::archived_of(db, user.user_id, now, 1)
                .await?
                .is_empty(),
            coins: balance(ctx, user).await,
        };
        Ok(delete_screen(losses))
    })
}

/// "Two" up to nine, digits from ten.
fn count(n: usize) -> String {
    const WORDS: [&str; 10] = [
        "No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
    ];
    WORDS
        .get(n)
        .map_or_else(|| n.to_string(), |w| (*w).to_owned())
}

/// The sentence with their own numbers.
fn losses_line(l: Losses) -> String {
    let coins = match l.coins {
        Some(0) => None,
        Some(1) => Some("1 coin".to_owned()),
        Some(n) => Some(format!("{n} coins")),
        None => Some("coins".to_owned()),
    };
    let gone = match (l.saved_pictures, coins) {
        (true, Some(c)) => Some(format!("your saved pictures and {c} are gone for good.")),
        (true, None) => Some("your saved pictures are gone for good.".to_owned()),
        (false, Some(c)) => Some(format!("your {c} are gone for good.")),
        (false, None) => None,
    }
    .map(|s| s.replace("your 1 coin are", "your coin is"));
    let down = match l.tiles {
        0 => None,
        1 => Some("One tile comes down now".to_owned()),
        n => Some(format!("{} tiles come down now", count(n))),
    };
    match (down, gone) {
        (Some(d), Some(g)) => format!("{d}, and {g}"),
        (Some(d), None) => format!("{d}."),
        (None, Some(g)) => {
            let mut c = g.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
        (None, None) => "You have nothing on the wall.".to_owned(),
    }
}

/// The question (pure: snapshot-tested).
pub fn delete_screen(losses: Losses) -> Screen {
    Screen::sheet("me_delete", DELETE_ROUTE)
        .title("Delete your account?")
        .body(ui![
            text(losses_line(losses)),
            text("It is one account for everything on baldosa.app, so what you keep in Tasks goes too.")
                .tone(TextTone::Secondary),
        ])
        .footer(ui![
            button("Delete everything", Action::call("account.delete")).destructive(),
            button("Keep my account", Action::dismiss()),
        ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_counts_what_goes() {
        let line = |tiles, saved_pictures, coins| {
            losses_line(Losses {
                tiles,
                saved_pictures,
                coins,
            })
        };
        assert_eq!(
            line(2, true, Some(30)),
            "Two tiles come down now, and your saved pictures and 30 coins are gone for good."
        );
        assert_eq!(
            line(1, false, Some(1)),
            "One tile comes down now, and your coin is gone for good."
        );
        assert_eq!(line(0, false, Some(30)), "Your 30 coins are gone for good.");
        assert_eq!(line(12, false, Some(0)), "12 tiles come down now.");
        assert_eq!(line(0, false, Some(0)), "You have nothing on the wall.");
        assert_eq!(line(0, false, None), "Your coins are gone for good.");
    }
}
