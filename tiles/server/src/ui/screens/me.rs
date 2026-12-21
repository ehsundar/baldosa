//! `/me`: profile and sign-out (`tiles/docs/api.md` §3.1). The name, picture, sessions and
//! devices belong to the platform account (identity service).

use bui::{Screen, build::*};
use futures::future::BoxFuture;

use crate::{
    auth::SessionUser,
    config::Config,
    error::ApiError,
    ui::{RouteParams, UiCtx},
};

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        Ok(screen(ctx.config(), user))
    })
}

/// The screen for `user` (pure: snapshot-tested).
pub fn screen(config: &Config, user: &SessionUser) -> Screen {
    let mut profile = vec![Component::from(
        row(user.display_name.clone())
            .leading(RowLeading::Avatar {
                name: user.display_name.clone(),
                url: user.avatar_url.clone(),
            })
            .subtitle(user.email.clone()),
    )];
    if user.is_admin() {
        profile.push(badge("Admin", Tone::Info).into());
    }

    let mut places = vec![
        Component::from(
            row("My tiles")
                .icon(Icon::Grid)
                .subtitle("Your tiles and listings")
                .action(Action::navigate("/me/tiles")),
        ),
        Component::from(
            row("Wallet")
                .icon(Icon::Wallet)
                .subtitle("Balance and passes")
                .action(Action::navigate("/wallet")),
        ),
    ];
    if user.is_admin() {
        places.push(
            row("Admin")
                .icon(Icon::Admin)
                .subtitle("Users, wallet, reports, world and the audit log")
                .action(Action::navigate("/admin"))
                .into(),
        );
    }
    let mut body = vec![
        section("Profile", profile).into(),
        group(places).into(),
        section(
            "Account",
            ui![row("Platform account")
                .icon(Icon::User)
                .subtitle("One name, picture and sign-in for every ehsandar.dev app.")],
        )
        .footer("Signing out everywhere ends your sessions on every device and app.")
        .into(),
    ];
    if user.is_admin() || config.dev_auth {
        body.push(
            section(
                "Tools",
                ui![row("Component gallery")
                    .icon(Icon::Settings)
                    .action(Action::navigate("/dev/gallery"))],
            )
            .into(),
        );
    }

    Screen::push("me", "/me")
        .title("Your profile")
        .refresh_on([Key::me()])
        .body(body)
        .footer(ui![
            button("Sign out", Action::sign_out()).icon(Icon::SignOut),
            button("Sign out everywhere", Action::call("session.revoke_all"))
                .destructive()
                .confirm(
                    confirm("Sign out everywhere?", "Sign out everywhere", "Cancel")
                        .message("Every device, including this one, will need to sign in again.")
                        .destructive()
                ),
        ])
}
