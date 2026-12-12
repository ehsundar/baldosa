//! `/sign-in`: the sign-in prompt with the `sign_in` island (`docs/07-auth.md` §3,
//! `docs/12-server-driven-ui.md` §4.2). `?then=<route>` navigates there after signing in; without it
//! the sheet is dismissed.

use bui::{Screen, build::*, validate::check_route};
use futures::future::BoxFuture;

use crate::{
    error::ApiError,
    ui::{RouteParams, UiCtx},
};

/// A safe `then` route: a plain in-app route that is not the sign-in screen itself.
fn then_route(p: &RouteParams) -> Option<&str> {
    p.query("then")
        .filter(|r| check_route(r).is_ok() && !r.starts_with("/sign-in"))
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move { Ok(screen(ctx, then_route(p))) })
}

pub fn screen(ctx: &UiCtx, then: Option<&str>) -> Screen {
    let route = match then {
        Some(t) => format!("/sign-in?then={}", encode_query(t)),
        None => "/sign-in".to_owned(),
    };
    let s = Screen::sheet("sign_in", route)
        .title("Sign in")
        .refresh_on([Key::me()]);
    if let Some(user) = &ctx.viewer {
        return s.body(ui![
            text(format!("You're signed in as {}.", user.display_name)),
            button("Your profile", Action::navigate("/me")).primary(),
        ]);
    }
    let after = match then {
        Some(t) => Action::navigate(t),
        None => Action::dismiss(),
    };
    s.body(ui![
        title("Sign in to Baldosa"),
        super::cms_copy(
            "sign-in-intro",
            text("Sign in to buy tiles, edit your listings and see your wallet. Browsing the wall needs no account."),
        ),
        native(
            Island::SignIn(SignInProps {
                providers: vec![SignInProvider::Google],
                then: Some(Box::new(after)),
            }),
            banner(Tone::Warning, "Update the app to sign in."),
        ),
    ])
}

/// Percent-encodes a route for use as a query value (only what routes may contain needs care).
/// Percent-encodes a query value (unreserved characters and `/ , @` stay).
pub fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'/'
            | b','
            | b'@' => {
                out.push(char::from(b));
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode_query("/rent/3/-4"), "/rent/3/-4");
        assert_eq!(
            encode_query("/listing/edit?rental=a&b"),
            "/listing/edit%3Frental%3Da%26b"
        );
    }
}
