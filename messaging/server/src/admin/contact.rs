//! What people wrote to us (messaging/docs/messaging.md §8a, [`crate::contact`]).
//!
//! | Route | Shows |
//! |---|---|
//! | `/admin/contact` | Waiting ones, the oldest first, then answered ones |
//! | `/admin/waiting` | The waiting ones as rows, for Baldosa's "Today" (ADR-0072) |
//! | `/admin/contact/{id}` | One: their words, what they said about their screen and browser, and the answer |
//!
//! | Action | Does |
//! |---|---|
//! | `admin.contact.answer` | `id`, `answer` → emails it to them, once |
//! | `admin.contact.close` | `id` → closes it without an answer |

use bui::{
    Action, ActionResult, ButtonStyle, DisplayValue, Icon, Params, Screen, TextTone, Tone,
    build::*, ui,
};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::{
    contact::{self, Contact},
    error::{ActionError, ApiError, invalid},
    ui::Ctx,
};

const FORM: &str = "answer";
/// Characters of a message shown in the list.
const PREVIEW_CHARS: usize = 80;

fn when(t: time::OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(
        t.format(&Rfc3339).unwrap_or_default(),
        bui::DateStyle::Relative,
    )
}

fn preview(words: &str) -> String {
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= PREVIEW_CHARS {
        return line;
    }
    let cut: String = line.chars().take(PREVIEW_CHARS).collect();
    format!("{}\u{2026}", cut.trim_end())
}

fn who(c: &Contact) -> String {
    match &c.email {
        Some(e) => format!("{e}, not signed in"),
        None => "Signed in".to_owned(),
    }
}

pub async fn contact_list(ctx: &Ctx) -> Result<Screen, ApiError> {
    let all = contact::list(ctx.db(), ctx.config().limits.admin.page_size).await?;
    let item = |c: &Contact| {
        row(preview(&c.body))
            .subtitle(format!("{} \u{b7} {}", c.app, who(c)))
            .trailing_value(when(c.created_at))
            .action(Action::navigate(format!("/admin/contact/{}", c.id)))
    };
    let (open, done): (Vec<_>, Vec<_>) = all.iter().partition(|c| c.answered_at.is_none());
    let mut body = ui![section(
        "Waiting for an answer",
        ui![list(open.into_iter().map(item).collect())
            .id("waiting")
            .empty(empty_state("Nobody is waiting").icon(Icon::Check))]
    )];
    if !done.is_empty() {
        body.push(
            section(
                "Done",
                ui![list(done.into_iter().map(item).collect()).id("done")],
            )
            .into(),
        );
    }
    Ok(Screen::push("messaging_admin_contact", "/admin/contact")
        .title("Write to us")
        .refresh_on([super::key()])
        .body(body))
}

/// `/admin/waiting`: who waits for an answer, for another app's admin screen (ADR-0072).
pub async fn waiting(ctx: &Ctx) -> Result<Screen, ApiError> {
    let rows: Vec<_> = contact::list(ctx.db(), ctx.config().limits.admin.page_size)
        .await?
        .iter()
        .filter(|c| c.answered_at.is_none())
        .map(|c| {
            row("Somebody wrote to us")
                .icon(Icon::Mail)
                .subtitle(format!("\u{201c}{}\u{201d}", preview(&c.body)))
                .trailing_value(when(c.created_at))
                .action(Action::navigate(bui_server::admin::elsewhere(
                    crate::auth::APP,
                    &format!("/contact/{}", c.id),
                )))
        })
        .collect();
    let body = if rows.is_empty() {
        ui![caption("No messages are waiting.")]
    } else {
        ui![list(rows)]
    };
    Ok(Screen::push("messaging_admin_waiting", "/admin/waiting")
        .title("Waiting for an answer")
        .refresh_on([super::key()])
        .body(body))
}

pub async fn detail(ctx: &Ctx, id: &str) -> Result<Screen, ApiError> {
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let c = contact::get(ctx.db(), id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let mut facts = vec![
        ("From".to_owned(), DisplayValue::text(who(&c))),
        ("App".to_owned(), DisplayValue::text(c.app.clone())),
        ("Sent".to_owned(), when(c.created_at)),
    ];
    if let Some(user) = c.user_id {
        facts.push(("Person".to_owned(), DisplayValue::text(user.to_string())));
    }
    if let Some(about) = &c.about {
        facts.push(("Came from".to_owned(), DisplayValue::text(about.clone())));
    }
    if let Some(device) = &c.device {
        facts.push(("Browser".to_owned(), DisplayValue::text(device.clone())));
    }
    let mut body = ui![
        section("They wrote", paragraphs(&c.body)),
        section("About it", ui![key_value(facts)]),
    ];
    let s = Screen::push(
        "messaging_admin_contact_one",
        format!("/admin/contact/{id}"),
    )
    .title("A message to us")
    .refresh_on([super::key()]);
    if let Some(at) = c.answered_at {
        body.push(match &c.answer {
            Some(a) => section("You answered", paragraphs(a)).into(),
            None => section("Closed", ui![text("Closed without an answer.")]).into(),
        });
        body.push(key_value(vec![("Done".to_owned(), when(at))]).into());
        return Ok(s.body(body));
    }
    let chars = ctx.config().limits.messaging.contact.chars;
    body.push(
        section(
            "Your answer",
            ui![
                form(
                    FORM,
                    ui![
                        hidden("id", id.to_string()),
                        text_area("answer", "Answer")
                            .lines(6)
                            .required()
                            .max_len(u32::try_from(chars).unwrap_or(u32::MAX)),
                        button("Send the answer", Action::submit("admin.contact.answer")).primary(),
                    ],
                )
                .on_submit(Action::submit("admin.contact.answer")),
                text("It goes to them by email, once.").tone(TextTone::Secondary),
                button(
                    "Close without an answer",
                    Action::call("admin.contact.close").param("id", id.to_string()),
                )
                .style(ButtonStyle::Plain),
            ],
        )
        .into(),
    );
    Ok(s.body(body))
}

/// Their words, a paragraph per line.
fn paragraphs(words: &str) -> Vec<bui::Component> {
    words
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| text(l).into())
        .collect()
}

fn id_of(p: &Params) -> Result<Uuid, ActionError> {
    super::text(p, "id")?
        .parse()
        .map_err(|_| ApiError::NotFound.into())
}

pub async fn answer(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let by = ctx.signed_in()?.user_id;
    let id = id_of(p)?;
    let words = super::text(p, "answer")?.replace("\r\n", "\n");
    let words = words.trim();
    let max = ctx.config().limits.messaging.contact.chars;
    if words.is_empty()
        || words.chars().count() > max
        || words.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(invalid(
            "answer",
            format!("Write an answer, in up to {max} characters."),
        ));
    }
    contact::answer(ctx, by, id, Some(words)).await?;
    Ok(ActionResult::ok()
        .toast("Answered. The email is on its way.", Tone::Positive)
        .invalidate([super::key()])
        .then(Action::navigate("/admin/contact")))
}

pub async fn close(ctx: &Ctx, p: &Params) -> Result<ActionResult, ActionError> {
    let by = ctx.signed_in()?.user_id;
    contact::answer(ctx, by, id_of(p)?, None).await?;
    Ok(ActionResult::ok()
        .toast("Closed.", Tone::Positive)
        .invalidate([super::key()])
        .then(Action::navigate("/admin/contact")))
}
