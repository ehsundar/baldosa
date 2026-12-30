//! `/admin/people/{id}/so-far`: what somebody has on the wall and since when they are here. The store embeds it
//! where somebody asks for coins (ADR-0072).

use bui::{Screen, build::*};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    repo::{
        listings::{self, Lit},
        members,
    },
    ui::{RouteParams, UiCtx},
};

use super::{super::long_day, on_the_wall, uuid_param};

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "id")?;
        let db = &ctx.state.db;
        let person = members::summary(db, id).await?;
        let most = i64::from(ctx.config().limits.api.today_pictures);
        let lit = listings::on_the_wall_of(db, id, most).await?;
        Ok(screen(ctx.config(), id, person.map(|p| p.created_at), &lit))
    })
}

/// The screen (pure: snapshot-tested).
pub fn screen(config: &Config, id: Uuid, since: Option<OffsetDateTime>, lit: &[Lit]) -> Screen {
    let tiles: Component = if lit.is_empty() {
        text("Nothing on the wall yet.")
            .tone(TextTone::Secondary)
            .into()
    } else {
        on_the_wall(config, lit).into()
    };
    let mut body = vec![tiles];
    // Somebody who has only been to other apps is no member here.
    if let Some(since) = since {
        let day = format!("Here since {} {}.", long_day(since), since.year());
        body.push(caption(day).into());
    }
    Screen::push("admin_so_far", format!("/admin/people/{id}/so-far"))
        .title("Their tiles so far")
        .body(body)
}
