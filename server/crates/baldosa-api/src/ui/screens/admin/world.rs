//! `/admin/world`: the world's bounds and the grow form (`docs/runbooks/admin-operations.md`). "Preview"
//! (`admin.world.preview`) replaces the screen with the new bounds and a confirm button
//! (`admin.world.grow`); growth cannot be undone.

use baldosa_core::grid::WorldBounds;
use baldosa_ui::{Screen, build::*};
use futures::future::BoxFuture;

use crate::{
    config::Config,
    error::ApiError,
    repo::world,
    ui::{RouteParams, UiCtx},
};

use super::area_key;

pub const GROW_FORM: &str = "grow";
pub const NORTH: &str = "north";
pub const SOUTH: &str = "south";
pub const EAST: &str = "east";
pub const WEST: &str = "west";
/// The edges in form order, with their labels.
pub const EDGES: [(&str, &str); 4] = [
    (NORTH, "North (top)"),
    (SOUTH, "South (bottom)"),
    (EAST, "East (right)"),
    (WEST, "West (left)"),
];

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let w = world::get(&ctx.state.db)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?
            .ok_or(ApiError::NotFound)?;
        Ok(screen(ctx.config(), w.bounds, w.version))
    })
}

/// `x min..=max, y min..=max (W × H)`.
pub fn describe(b: WorldBounds) -> String {
    format!(
        "x {}..{}, y {}..{} ({} × {})",
        b.min_x(),
        b.max_x(),
        b.min_y(),
        b.max_y(),
        b.width(),
        b.height()
    )
}

fn bounds_value(b: WorldBounds) -> Vec<(String, DisplayValue)> {
    vec![
        (
            "Size".to_owned(),
            DisplayValue::text(format!("{} × {} tiles", b.width(), b.height())),
        ),
        (
            "Columns (x)".to_owned(),
            DisplayValue::text(format!("{} to {}", b.min_x(), b.max_x())),
        ),
        (
            "Rows (y)".to_owned(),
            DisplayValue::text(format!("{} to {}", b.min_y(), b.max_y())),
        ),
    ]
}

/// The grow form; `admin.world.preview` and `admin.world.grow` check submissions with it.
pub fn grow_form(config: &Config, values: [i64; 4]) -> Form {
    let max = i64::from(config.limits.world.grow_per_edge_max);
    let children: Vec<Component> = EDGES
        .iter()
        .zip(values)
        .map(|((name, label), v)| stepper(*name, *label, 0, max, v.clamp(0, max)).into())
        .collect();
    form(GROW_FORM, children).on_submit(Action::submit("admin.world.preview"))
}

/// The world screen (pure: snapshot-tested).
pub fn screen(config: &Config, b: WorldBounds, version: i64) -> Screen {
    let w = &config.limits.world;
    let mut kv = bounds_value(b);
    kv.push(("Version".to_owned(), DisplayValue::number(version)));
    Screen::push("admin_world", "/admin/world")
        .title("World")
        .refresh_on([area_key("world")])
        .body(ui![
            section("Bounds", ui![key_value(kv)]),
            section(
                "Grow",
                ui![
                    grow_form(config, [0; 4]),
                    caption(format!(
                        "Each edge grows by up to {} tiles, up to {} × {} in total. The world never \
                         shrinks.",
                        w.grow_per_edge_max, w.max_width, w.max_height
                    )),
                ]
            ),
        ])
        .footer(ui![
            button(
                "Preview",
                Action::submit_form("admin.world.preview", GROW_FORM)
            )
            .primary()
        ])
}

/// The preview: before and after, and a confirm button carrying the same growth.
pub fn preview_screen(before: WorldBounds, after: WorldBounds, values: [i64; 4]) -> Screen {
    let mut grow = Action::call("admin.world.grow");
    for ((name, _), v) in EDGES.iter().zip(values) {
        grow = grow.param(*name, v);
    }
    Screen::push("admin_world_preview", "/admin/world")
        .title("Grow the world?")
        .refresh_on([area_key("world")])
        .body(ui![
            section("Now", ui![key_value(bounds_value(before))]),
            section("After growing", ui![key_value(bounds_value(after))]),
            banner(
                Tone::Warning,
                "Growth cannot be undone: the world never shrinks. Open clients pick up the new \
                 bounds within seconds.",
            ),
        ])
        .footer(ui![
            button("Grow the world", grow).primary(),
            button(
                "Back",
                Action::navigate_as("/admin/world", Presentation::Replace)
            ),
        ])
}
