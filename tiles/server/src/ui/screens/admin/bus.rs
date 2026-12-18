//! `/admin/bus/…`: the bus's ready-made admin screens (`bus::admin`, `bus/docs/bus.md` §4) — subscriptions
//! and dead letters, messages filtered by topic, key, correlation or status, deliveries with their
//! attempts, timelines and schedules. Their actions are in `ui::actions::admin` (`admin.bus.*`).

use bui::Screen;
use futures::future::BoxFuture;

use crate::{
    error::ApiError,
    ui::{RouteParams, UiCtx, screens::cursor},
};

use super::uuid_param;

fn internal(e: bus::Error) -> ApiError {
    match e {
        bus::Error::Database(e) => ApiError::Database(e),
        other => ApiError::Internal(other.into()),
    }
}

fn page(ctx: &UiCtx) -> usize {
    ctx.config().limits.api.list_page_size as usize
}

fn query(p: &RouteParams) -> impl Fn(&str) -> Option<String> + '_ {
    |k| p.query(k).map(str::to_owned)
}

pub fn build_overview<'a>(
    ctx: &'a UiCtx,
    _: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        bus::admin::overview(&ctx.state.db, page(ctx))
            .await
            .map_err(internal)
    })
}

pub fn build_messages<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let f = bus::admin::message_filter(query(p)).ok_or(ApiError::NotFound)?;
        bus::admin::messages(&ctx.state.db, &f, page(ctx))
            .await
            .map_err(internal)
    })
}

pub fn build_message<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "id")?;
        bus::admin::message(&ctx.state.db, id)
            .await
            .map_err(internal)?
            .ok_or(ApiError::NotFound)
    })
}

pub fn build_deliveries<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let f = bus::admin::delivery_filter(query(p)).ok_or(ApiError::NotFound)?;
        bus::admin::deliveries(&ctx.state.db, &f, page(ctx))
            .await
            .map_err(internal)
    })
}

pub fn build_delivery<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id: i64 = p.path("id")?.parse().map_err(|_| ApiError::NotFound)?;
        bus::admin::delivery(&ctx.state.db, id)
            .await
            .map_err(internal)?
            .ok_or(ApiError::NotFound)
    })
}

pub fn build_timeline<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let correlation = uuid_param(p, "correlation")?;
        // A story is short; a page and a half is plenty before it becomes a search.
        bus::admin::timeline(&ctx.state.db, correlation, page(ctx) * 4)
            .await
            .map_err(internal)
    })
}

pub fn build_schedules<'a>(
    ctx: &'a UiCtx,
    _: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move { bus::admin::schedules(&ctx.state.db).await.map_err(internal) })
}

pub fn build_schedule<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        bus::admin::schedule(&ctx.state.db, p.path("name")?)
            .await
            .map_err(internal)?
            .ok_or(ApiError::NotFound)
    })
}

pub fn build_log<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let before = cursor::<i64>(p)?;
        bus::admin::log(&ctx.state.db, before, page(ctx))
            .await
            .map_err(internal)
    })
}

/// Runs a bus admin action as the signed-in admin (recorded in `bus.admin_log` by user id).
pub fn action<'a>(
    ctx: &'a UiCtx,
    values: bui::Params,
    id: &'static str,
) -> BoxFuture<'a, Result<bui::ActionResult, ApiError>> {
    Box::pin(async move {
        let admin = ctx.user()?;
        bus::admin::action(&ctx.state.db, &admin.user_id.to_string(), id, &values)
            .await
            .map_err(internal)?
            .ok_or(ApiError::NotFound)
    })
}
