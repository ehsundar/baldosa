//! The admin's Suppressions (messaging/docs/messaging.md §11): addresses that are no longer sent to.
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/suppressions[?hash=<hex>&lifted=1]` | Suppressions in force (or lifted ones too), newest first; a search by address |
//! | `/admin/suppressions/{id}` | One suppression; **lift** it with a note |
//!
//! | Action | Does |
//! |---|---|
//! | `admin.suppressions.search` | `address` → hashed here (never stored or put in a URL) → the list for that hash |
//! | `admin.suppression.lift` | `id`, `note` → lifts it (recorded in `admin_log`) |

use std::collections::BTreeMap;

use bui::{Action, ActionResult, DisplayValue, Icon, Params, Screen, Tone, build::*, ui};
use serde_json::json;
use time::format_description::well_known::Rfc3339;

use crate::{
    connectors::Address,
    error::{ActionError, ApiError, invalid},
    suppressions,
    ui::Ctx,
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn when(t: time::OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(
        t.format(&Rfc3339).unwrap_or_default(),
        bui::DateStyle::Relative,
    )
}

pub async fn suppressions_list(
    ctx: &Ctx,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    let size = ctx.config().limits.admin.page_size;
    let hash = match query.get("hash").filter(|h| !h.is_empty()) {
        Some(h) => Some(unhex(h).ok_or(ApiError::NotFound)?),
        None => None,
    };
    let lifted = query.get("lifted").is_some_and(|v| v == "1");
    let rows = sqlx::query!(
        "SELECT id, channel, address_masked, reason, detail, created_at, lifted_at
           FROM suppressions
          WHERE ($1::bytea IS NULL OR address_hash = $1) AND ($2 OR lifted_at IS NULL)
          ORDER BY created_at DESC, id DESC
          LIMIT $3",
        hash,
        lifted,
        size
    )
    .fetch_all(ctx.db())
    .await?;
    let items: Vec<bui::Row> = rows
        .into_iter()
        .map(|s| {
            let mut r = row(format!("{} · {}", s.address_masked, s.channel))
                .subtitle(match &s.detail {
                    Some(d) => format!("{}: {d}", s.reason),
                    None => s.reason.clone(),
                })
                .trailing_value(when(s.created_at))
                .action(Action::navigate(format!("/admin/suppressions/{}", s.id)));
            if s.lifted_at.is_some() {
                r = r.badge(badge("Lifted", Tone::Neutral));
            }
            r
        })
        .collect();
    let search = form(
        "search",
        ui![
            text_field("address", "Address"),
            button("Search", Action::submit("admin.suppressions.search"))
        ],
    );
    let mut route = "/admin/suppressions".to_owned();
    let mut q = Vec::new();
    if let Some(h) = &hash {
        q.push(format!("hash={}", hex(h)));
    }
    if lifted {
        q.push("lifted=1".to_owned());
    }
    if !q.is_empty() {
        route = format!("{route}?{}", q.join("&"));
    }
    let toggle_lifted = if lifted {
        link("Hide lifted", Action::navigate("/admin/suppressions"))
    } else {
        link(
            "Show lifted too",
            Action::navigate("/admin/suppressions?lifted=1"),
        )
    };
    Ok(Screen::push("messaging_admin_suppressions", route)
        .title("Suppressions")
        .refresh_on([super::key()])
        .body(ui![
            section("Search by address", ui![search]),
            toggle_lifted,
            list(items)
                .id("suppressions")
                .empty(empty_state("No suppressed addresses").icon(Icon::Mail))
        ]))
}

pub async fn detail(ctx: &Ctx, id: &str) -> Result<Screen, ApiError> {
    let id: i64 = id.parse().map_err(|_| ApiError::NotFound)?;
    let s = sqlx::query!(
        "SELECT channel, address_masked, reason, detail, provider_event, created_at,
                lifted_by, lifted_note, lifted_at
           FROM suppressions WHERE id = $1",
        id
    )
    .fetch_optional(ctx.db())
    .await?
    .ok_or(ApiError::NotFound)?;
    let mut facts = vec![
        (
            "Address".to_owned(),
            DisplayValue::text(s.address_masked.clone()),
        ),
        ("Channel".to_owned(), DisplayValue::text(s.channel)),
        ("Reason".to_owned(), DisplayValue::text(s.reason)),
        ("Since".to_owned(), when(s.created_at)),
    ];
    if let Some(d) = s.detail {
        facts.push(("Detail".to_owned(), DisplayValue::text(d)));
    }
    if let Some(e) = s.provider_event {
        facts.push(("Provider event".to_owned(), DisplayValue::text(e)));
    }
    let mut body = ui![key_value(facts)];
    if let Some(at) = s.lifted_at {
        body.push(
            key_value([
                ("Lifted".to_owned(), when(at)),
                (
                    "By".to_owned(),
                    DisplayValue::text(s.lifted_by.map(|u| u.to_string()).unwrap_or_default()),
                ),
                (
                    "Note".to_owned(),
                    DisplayValue::text(s.lifted_note.unwrap_or_default()),
                ),
            ])
            .into(),
        );
    } else {
        body.push(
            section(
                "Lift",
                ui![form(
                    "lift",
                    ui![
                        hidden("id", id.to_string()),
                        text_area("note", "Why (kept with the suppression)"),
                        button(
                            "Lift the suppression",
                            Action::submit("admin.suppression.lift")
                        )
                    ]
                )],
            )
            .into(),
        );
    }
    Ok(Screen::push(
        "messaging_admin_suppression",
        format!("/admin/suppressions/{id}"),
    )
    .title(s.address_masked)
    .refresh_on([super::key()])
    .body(body))
}

pub async fn search(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let address = super::text(p, "address")?;
    let address = address.trim();
    if address.is_empty() {
        return Ok(ActionResult::ok().then(Action::navigate("/admin/suppressions")));
    }
    if !address.contains('@') || address.chars().count() > ctx.config().limits.admin.search_chars {
        return Err(invalid("address", "An email address."));
    }
    let hash = Address::Email(address.to_owned()).hash();
    Ok(ActionResult::ok().then(Action::navigate(format!(
        "/admin/suppressions?hash={}&lifted=1",
        hex(&hash)
    ))))
}

pub async fn lift(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let by = ctx.signed_in()?.user_id;
    let id: i64 = super::text(p, "id")?
        .parse()
        .map_err(|_| invalid("id", "Unknown suppression."))?;
    let note = super::text(p, "note")?;
    let note = note.trim();
    if note.is_empty() {
        return Err(invalid("note", "Say why, for the record."));
    }
    if note.chars().count() > ctx.config().limits.admin.note_chars {
        return Err(invalid("note", "Shorter, please."));
    }
    let mut tx = ctx.db().begin().await?;
    if !suppressions::lift(&mut tx, id, by, note).await? {
        return Err(ApiError::NotFound.into());
    }
    sqlx::query!(
        "INSERT INTO admin_log (actor, action, target, details) VALUES ($1, 'suppression.lift', $2, $3)",
        by,
        id.to_string(),
        json!({ "note": note })
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ActionResult::ok()
        .toast("Lifted: the address can be sent to again.", Tone::Positive)
        .invalidate([super::key()]))
}
