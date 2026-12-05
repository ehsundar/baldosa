//! `/dev/gallery`: every BUI conformance fixture as a screen, to compare renderers side by side
//! (`docs/12-server-driven-ui.md` §14). Admins, or anyone while `dev_auth` is on.

use baldosa_ui::{
    Screen,
    build::*,
    fixtures::{self, FixtureKind},
};
use futures::future::BoxFuture;

use crate::{
    error::ApiError,
    ui::{RouteParams, UiCtx},
};

fn screen_fixtures() -> Vec<fixtures::Fixture> {
    fixtures::all()
        .into_iter()
        .filter(|f| f.conforms && f.kind == FixtureKind::Screen)
        .collect()
}

pub fn build_index<'a>(
    _: &'a UiCtx,
    _: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move { Ok(index()) })
}

/// Rows linking to every conforming screen fixture.
pub fn index() -> Screen {
    let rows = screen_fixtures()
        .into_iter()
        .map(|f| {
            row(f.name)
                .subtitle(f.description)
                .action(Action::navigate(format!("/dev/gallery/{}", f.name)))
        })
        .collect();
    Screen::push("gallery", "/dev/gallery")
        .title("Component gallery")
        .body(ui![
            text(
                "Every BUI 1.0 conformance fixture. Open the same entry on each client to compare."
            ),
            list(rows).id("fixtures"),
        ])
}

pub fn build_fixture<'a>(
    _: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let name = p.path("name")?;
        let fixture = screen_fixtures()
            .into_iter()
            .find(|f| f.name == name)
            .ok_or(ApiError::NotFound)?;
        let mut screen: Screen =
            serde_json::from_value(fixture.document).map_err(|e| ApiError::Internal(e.into()))?;
        // Served under the gallery, whatever route the fixture names.
        screen.route = format!("/dev/gallery/{name}");
        Ok(screen)
    })
}
