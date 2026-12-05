//! `/admin/vouchers` (list), `/admin/vouchers/new` (create) and `/admin/vouchers/{id}` (details,
//! disable, redemptions).

use baldosa_ui::{Screen, build::*};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    repo::vouchers::{self, Redemption, Voucher},
    ui::{
        RouteParams, UiCtx,
        screens::{cursor, rfc3339, short_date, split_page},
    },
};

use super::{area_key, item_key, users::suggested_amount, uuid_param};

pub const NEW_FORM: &str = "voucher";
pub const CODE: &str = "code";
pub const AMOUNT: &str = "amount";
pub const MAX_REDEMPTIONS: &str = "max_redemptions";
pub const EXPIRES_ON: &str = "expires_on";
pub const NOTE: &str = "note";
pub const VOUCHER_ID: &str = "voucher_id";
pub const VOUCHERS_LIST: &str = "vouchers";
pub const REDEMPTIONS_LIST: &str = "redemptions";

/// The new-voucher form; `admin.voucher.create` checks submissions with it.
pub fn new_form(config: &Config) -> Form {
    let c = &config.limits.coins;
    form(
        NEW_FORM,
        ui![
            text_field(CODE, "Code")
                .placeholder("SOL-TEJA-4821")
                .help("Leave empty to generate one. Letters, digits and hyphens.")
                .autocapitalise(Autocapitalise::Characters)
                .max_len(c.voucher_code_max),
            stepper(
                AMOUNT,
                "Coins",
                1,
                c.voucher_amount_max,
                suggested_amount(config, c.voucher_amount_max)
            ),
            stepper(
                MAX_REDEMPTIONS,
                "Maximum redemptions",
                1,
                i64::from(c.voucher_max_redemptions_max),
                1
            ),
            text_field(EXPIRES_ON, "Last day (optional)")
                .placeholder("2027-01-31")
                .help("The code works until the end of this day (UTC).")
                .pattern(r"^\d{4}-\d{2}-\d{2}$", "Use the form YYYY-MM-DD."),
            text_field(NOTE, "Note (optional)")
                .placeholder("Family")
                .help("Only admins see this.")
                .max_len(c.memo_max),
        ],
    )
    .on_submit(Action::submit("admin.voucher.create"))
}

/// Status of a voucher at `now`, with its badge tone.
pub fn status(v: &Voucher, now: OffsetDateTime) -> (&'static str, Tone) {
    if v.disabled_at.is_some() {
        ("Disabled", Tone::Neutral)
    } else if v.expires_at.is_some_and(|e| now >= e) {
        ("Expired", Tone::Neutral)
    } else if v.redeemed_count >= v.max_redemptions {
        ("Used up", Tone::Info)
    } else {
        ("Active", Tone::Positive)
    }
}

fn voucher_row(v: &Voucher, now: OffsetDateTime) -> Row {
    let (text, tone) = status(v, now);
    let mut subtitle = format!(
        "{} coins · {} of {} redeemed",
        v.amount, v.redeemed_count, v.max_redemptions
    );
    if let Some(note) = &v.note {
        subtitle.push_str(&format!(" · {note}"));
    }
    row(v.code.clone())
        .icon(Icon::Ticket)
        .subtitle(subtitle)
        .trailing(RowTrailing::Badge {
            text: text.into(),
            tone,
        })
        .action(Action::navigate(format!("/admin/vouchers/{}", v.id)))
}

pub fn build_list<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let before = cursor::<Uuid>(p)?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let rows = vouchers::list(&ctx.state.db, before, page as i64 + 1).await?;
        let (rows, more) = split_page(rows, page);
        let next = more
            .then(|| {
                rows.last()
                    .map(|v| format!("/admin/vouchers?before={}", v.id))
            })
            .flatten();
        Ok(list_screen(before, &rows, next, OffsetDateTime::now_utc()))
    })
}

/// The voucher list (pure: snapshot-tested).
pub fn list_screen(
    before: Option<Uuid>,
    rows: &[Voucher],
    next: Option<String>,
    now: OffsetDateTime,
) -> Screen {
    let route = before.map_or_else(
        || "/admin/vouchers".to_owned(),
        |b| format!("/admin/vouchers?before={b}"),
    );
    let mut l = list(rows.iter().map(|v| voucher_row(v, now)).collect())
        .id(VOUCHERS_LIST)
        .empty(
            empty_state("No vouchers yet")
                .icon(Icon::Ticket)
                .message("Create one and share its code with friends."),
        );
    if let Some(next) = next {
        l = l.next(next, 3);
    }
    Screen::push("admin_vouchers", route)
        .title("Vouchers")
        .refresh_on([area_key("vouchers")])
        .toolbar(ui![icon_button(
            Icon::Add,
            "New voucher",
            Action::navigate("/admin/vouchers/new")
        )])
        .body(ui![
            button("New voucher", Action::navigate("/admin/vouchers/new"))
                .primary()
                .icon(Icon::Add),
            l,
        ])
}

pub fn build_new<'a>(
    ctx: &'a UiCtx,
    _: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move { Ok(new_screen(ctx.config())) })
}

/// `/admin/vouchers/new` (pure: snapshot-tested).
pub fn new_screen(config: &Config) -> Screen {
    Screen::push("admin_voucher_new", "/admin/vouchers/new")
        .title("New voucher")
        .body(ui![
            new_form(config),
            caption("Each member can redeem a code once."),
        ])
        .footer(ui![button(
            "Create voucher",
            Action::submit_form("admin.voucher.create", NEW_FORM)
        )
        .primary()])
}

pub fn build_detail<'a>(
    ctx: &'a UiCtx,
    p: &'a RouteParams,
) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let id = uuid_param(p, "id")?;
        let before = cursor::<Uuid>(p)?;
        let db = &ctx.state.db;
        let v = vouchers::get(db, id).await?.ok_or(ApiError::NotFound)?;
        let page = ctx.config().limits.api.list_page_size as usize;
        let rows = vouchers::redemptions(db, id, before, page as i64 + 1).await?;
        let (rows, more) = split_page(rows, page);
        let next = more
            .then(|| {
                rows.last()
                    .map(|r| format!("/admin/vouchers/{id}?before={}", r.transfer_id))
            })
            .flatten();
        Ok(detail_screen(
            &v,
            &rows,
            before,
            next,
            OffsetDateTime::now_utc(),
        ))
    })
}

/// One voucher (pure: snapshot-tested).
pub fn detail_screen(
    v: &Voucher,
    rows: &[Redemption],
    before: Option<Uuid>,
    next: Option<String>,
    now: OffsetDateTime,
) -> Screen {
    let route = match before {
        Some(b) => format!("/admin/vouchers/{}?before={b}", v.id),
        None => format!("/admin/vouchers/{}", v.id),
    };
    let (state, _) = status(v, now);
    let mut items = vec![
        ("Code".to_owned(), DisplayValue::text(v.code.clone())),
        ("Coins".to_owned(), DisplayValue::coins(v.amount)),
        (
            "Redeemed".to_owned(),
            DisplayValue::text(format!("{} of {}", v.redeemed_count, v.max_redemptions)),
        ),
        (
            "Expires".to_owned(),
            match v.expires_at {
                Some(e) => DisplayValue::datetime(rfc3339(e), DateStyle::DateTime),
                None => DisplayValue::text("Never"),
            },
        ),
        ("Status".to_owned(), DisplayValue::text(state)),
        (
            "Created".to_owned(),
            DisplayValue::datetime(rfc3339(v.created_at), DateStyle::Date),
        ),
    ];
    if let Some(note) = &v.note {
        items.push(("Note".to_owned(), DisplayValue::text(note.clone())));
    }
    let mut actions: Vec<Component> = vec![
        button("Copy code", Action::copy(v.code.clone(), "Code copied."))
            .icon(Icon::Copy)
            .into(),
    ];
    if v.disabled_at.is_none() {
        actions.push(
            button(
                "Disable",
                Action::call("admin.voucher.disable").param(VOUCHER_ID, v.id.to_string()),
            )
            .destructive()
            .confirm(
                confirm(format!("Disable {}?", v.code), "Disable", "Cancel")
                    .message("Nobody can redeem it any more. Coins already redeemed stay.")
                    .destructive(),
            )
            .into(),
        );
    }
    let mut l = list(
        rows.iter()
            .map(|r| {
                row(r.display_name.clone())
                    .icon(Icon::User)
                    .subtitle(format!("{} · {}", r.email, short_date(r.created_at)))
                    .action(Action::navigate(format!("/admin/users/{}", r.user_id)))
            })
            .collect(),
    )
    .id(REDEMPTIONS_LIST)
    .empty(
        empty_state("Not redeemed yet")
            .icon(Icon::Ticket)
            .message("Share the code; redemptions appear here."),
    );
    if let Some(next) = next {
        l = l.next(next, 3);
    }
    Screen::push("admin_voucher", route)
        .title(v.code.clone())
        .refresh_on([area_key("vouchers"), item_key("vouchers", v.id)])
        .body(ui![
            key_value(items),
            hstack(actions),
            section("Redemptions", ui![l]),
        ])
}
