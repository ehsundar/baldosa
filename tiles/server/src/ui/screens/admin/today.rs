//! `/admin` ("Today"): what waits for an answer, what is new on the wall and how the week goes.
//!
//! Who asked for coins and who wrote to us is the store's and messaging's to tell, and the week's numbers are
//! stats': their own screens stand here as embeds ([`bui_server::admin::elsewhere`], ADR-0072), so each app
//! checks that whoever looks may see it. One that cannot answer leaves a line that says so.

use bui::{Presentation, Screen, build::*};
use bui_server::admin::elsewhere;
use futures::future::BoxFuture;
use time::{Duration, OffsetDateTime, UtcOffset};

use crate::{
    config::Config,
    error::ApiError,
    repo::{
        listings::{self, Lit},
        reports::{self, Report},
    },
    samples,
    ui::{RouteParams, UiCtx},
};

use super::{
    super::{day_and_month, my_tiles::picture_url, rfc3339},
    area_key, on_the_wall,
    reports::kind_line,
};

pub fn build<'a>(ctx: &'a UiCtx, _: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let db = &ctx.state.db;
        let limits = &ctx.config().limits.api;
        let now = OffsetDateTime::now_utc();
        let most = limits.today_reports as usize;
        let open = reports::open(db, None, most as i64 + 1).await?;
        let (open, more) = super::super::split_page(open, most);
        let new = listings::new_since(
            db,
            now - Duration::DAY,
            samples::OWNER,
            i64::from(limits.today_pictures),
        )
        .await?;
        // The store's permission: here only people who may do everything are known to have it.
        let makes_codes = ctx.user()?.can("store.admin.voucher.create");
        Ok(screen(ctx.config(), &open, more, &new, makes_codes, now))
    })
}

fn report_row(config: &Config, r: &Report) -> Component {
    let leading = match r.image_id.filter(|_| r.shown) {
        Some(id) => RowLeading::Image {
            url: picture_url(&config.into(), id),
            alt: String::new(),
            large: true,
        },
        None => RowLeading::Icon { icon: Icon::Flag },
    };
    row(r.listing_title.clone())
        .leading(leading)
        .subtitle(format!("Reported: {}", kind_line(&r.kind)))
        .trailing_value(DisplayValue::datetime(
            rfc3339(r.created_at),
            DateStyle::Relative,
        ))
        .action(Action::navigate(format!("/admin/reports/{}", r.id)))
        .into()
}

/// The screen (pure: snapshot-tested).
pub fn screen(
    config: &Config,
    open: &[Report],
    more: bool,
    new: &[Lit],
    makes_codes: bool,
    now: OffsetDateTime,
) -> Screen {
    let mut waiting: Vec<Component> = open.iter().map(|r| report_row(config, r)).collect();
    if waiting.is_empty() {
        waiting.push(caption("Nothing is reported.").into());
    }
    if more {
        waiting.push(
            button("All reports", Action::navigate("/admin/reports"))
                .plain()
                .into(),
        );
    }
    waiting.extend(ui![
        embed(
            elsewhere("store", "/waiting"),
            caption("Who asked for coins can\u{2019}t be shown right now."),
        )
        .id("asked-for-coins"),
        embed(
            elsewhere("messaging", "/waiting"),
            caption("Who wrote to us can\u{2019}t be shown right now."),
        )
        .id("wrote-to-us"),
    ]);
    let new: Component = if new.is_empty() {
        caption("Nobody put a picture up since yesterday.").into()
    } else {
        on_the_wall(config, new).into()
    };
    let s = Screen::push("admin", "/admin")
        .title("Today")
        .refresh_on([area_key("reports")])
        .refresh_on_appear()
        .body(ui![
            caption(day_and_month(now.to_offset(UtcOffset::UTC))),
            section("Needs you", waiting),
            section("New on the wall today", ui![new]),
            section(
                "This week",
                ui![embed(
                    elsewhere("stats", "/week"),
                    caption("This week\u{2019}s numbers can\u{2019}t be shown right now."),
                )
                .id("this-week"),]
            ),
        ]);
    if !makes_codes {
        return s;
    }
    s.footer(ui![button(
        "Make a code",
        Action::navigate_as(
            elsewhere("store", "/wallet/vouchers/new"),
            Presentation::Sheet
        )
    )
    .icon(Icon::Ticket)])
}
