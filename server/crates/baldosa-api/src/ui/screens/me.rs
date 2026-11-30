//! `/me`: profile, display name, sessions and sign-out (`docs/06-api.md` §3.1).

use baldosa_ui::{Screen, build::*};
use futures::future::BoxFuture;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    auth::SessionUser,
    config::Config,
    error::ApiError,
    repo::sessions::{self, SessionSummary},
    ui::{RouteParams, UiCtx},
};

/// Id of the display-name form.
pub const PROFILE_FORM: &str = "profile";
/// Input name of the display name.
pub const DISPLAY_NAME: &str = "display_name";

/// The display-name form. The same rules check submissions in `profile.update` (`Form::check`), so
/// client and server validate identically; caps come from `[limits.text]`.
pub fn profile_form(config: &Config, value: &str) -> Form {
    let t = &config.limits.text;
    form(
        PROFILE_FORM,
        ui![text_field(DISPLAY_NAME, "Display name")
            .value(value)
            .help("Shown on your tiles.")
            .autocapitalise(Autocapitalise::Words)
            .required()
            .min_len(t.display_name_min)
            .max_len(t.display_name_max)],
    )
    .on_submit(Action::submit("profile.update"))
}

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let list = sessions::list(&ctx.state.db, user.user_id).await?;
        Ok(screen(ctx.config(), user, &list))
    })
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.replace_nanosecond(0)
        .unwrap_or(t)
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn client_label(client: &str) -> &'static str {
    match client {
        "ios" => "iPhone or iPad",
        _ => "Web browser",
    }
}

/// The screen for `user` with their live `sessions` (pure: snapshot-tested).
pub fn screen(config: &Config, user: &SessionUser, list: &[SessionSummary]) -> Screen {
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

    let mut session_items: Vec<Component> = Vec::new();
    for s in list {
        let current = s.id == user.session_id;
        let r = row(client_label(&s.client)).icon(if s.client == "ios" {
            Icon::Phone
        } else {
            Icon::Grid
        });
        if current {
            session_items.push(
                r.trailing(RowTrailing::Badge {
                    text: "This device".into(),
                    tone: Tone::Positive,
                })
                .into(),
            );
        } else {
            session_items.push(
                card(ui![
                    r.trailing_value(DisplayValue::datetime(
                        rfc3339(s.last_seen_at),
                        DateStyle::Relative
                    )),
                    button(
                        "Sign out this device",
                        Action::call("session.revoke").param("session_id", s.id.to_string())
                    )
                    .destructive()
                    .confirm(
                        confirm("Sign out this device?", "Sign out", "Cancel")
                            .message("It will need to sign in again.")
                            .destructive()
                    ),
                ])
                .into(),
            );
        }
    }

    let mut places = vec![
        Component::from(
            row("My tiles")
                .icon(Icon::Grid)
                .subtitle("Your rentals and listings")
                .action(Action::navigate("/me/tiles")),
        ),
        Component::from(
            row("Wallet")
                .icon(Icon::Wallet)
                .subtitle("Balance, history and vouchers")
                .action(Action::navigate("/wallet")),
        ),
    ];
    if user.is_admin() {
        places.push(
            row("Admin")
                .icon(Icon::Admin)
                .subtitle("Users, vouchers, reports, world and the audit log")
                .action(Action::navigate("/admin"))
                .into(),
        );
    }
    let mut body = vec![
        section("Profile", profile).into(),
        group(places).into(),
        section(
            "Display name",
            ui![
                profile_form(config, &user.display_name),
                button(
                    "Save name",
                    Action::submit_form("profile.update", PROFILE_FORM)
                ),
            ],
        )
        .into(),
        section("Sessions", session_items)
            .footer(format!(
                "Sessions end after {} days without use.",
                config.limits.api.session_lifetime_days
            ))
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
