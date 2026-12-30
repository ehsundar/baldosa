//! The Bus admin section's screens and actions (feature `admin`), served by the `bus` app
//! (`baldosa serve bus`, ADR-0034) as its whole section of the admin site (ADR-0024): one bus, every
//! app, filterable by app.
//!
//! | Route | Screen |
//! |---|---|
//! | `/admin?app` | [`overview`]: subscriptions with their counts, dead letters, topics, apps |
//! | `/admin/messages?app&topic&key&correlation&subscription&status&before` | [`messages`] |
//! | `/admin/messages/{id}` | [`message`]: payload, headers, deliveries |
//! | `/admin/deliveries?app&subscription&status&topic&before` | [`deliveries`]: retry what matches |
//! | `/admin/deliveries/{id}` | [`delivery`]: attempts; replay or skip |
//! | `/admin/timeline/{correlation}` | [`timeline`]: one story across apps |
//! | `/admin/schedules?app`, `/admin/schedules/{name}` | [`schedules`], [`schedule`] |
//! | `/admin/log?before` | [`log`]: what people did by hand |
//!
//! A message's app is the one that published it (`bus.messages.app`); a delivery's, subscription's or
//! schedule's is the one it runs in. Every screen needs `bus.admin.view`; every action in [`ACTIONS`]
//! `bus.<action id>` (`bus.admin.bus.replay`…), checked by the `bus` app as for any action (ADR-0023).
//! Actions take the actor (a user id) for `bus.admin_log`. Screens refresh on [`key`], which every
//! action invalidates.

use bui::{
    Action, ActionResult, ChoiceStyle, Component, DateStyle, DisplayValue, FormValue, Key, Params,
    Presentation, RowTrailing, Screen, TextStyle, TextTone, Tone, build::*, ui,
};
use serde_json::Value;
use sqlx::PgPool;
use time::{OffsetDateTime, format_description::well_known::Rfc3339, macros::format_description};
use uuid::Uuid;

use crate::{
    Error,
    inspect::{
        self, DeliveryFilter, DeliveryRow, MessageFilter, STATUSES, ScheduleRow, SubscriptionStats,
    },
    names, ops,
};

/// Where the screens live: the home of the `bus` app's admin section.
pub const ROUTE: &str = "/admin";

/// Action ids (each needs `bus.<id>`).
pub mod actions {
    pub const MESSAGES_FILTER: &str = "admin.bus.messages.filter";
    pub const DELIVERIES_FILTER: &str = "admin.bus.deliveries.filter";
    pub const REPLAY: &str = "admin.bus.replay";
    pub const REPLAY_MATCHING: &str = "admin.bus.replay_matching";
    pub const SKIP: &str = "admin.bus.skip";
    pub const SUBSCRIPTION_PAUSE: &str = "admin.bus.subscription.pause";
    pub const SUBSCRIPTION_RESUME: &str = "admin.bus.subscription.resume";
    pub const SCHEDULE_PAUSE: &str = "admin.bus.schedule.pause";
    pub const SCHEDULE_RESUME: &str = "admin.bus.schedule.resume";
    pub const SCHEDULE_RUN: &str = "admin.bus.schedule.run";
}

/// Every action [`action`] runs.
pub const ACTIONS: [&str; 10] = [
    actions::MESSAGES_FILTER,
    actions::DELIVERIES_FILTER,
    actions::REPLAY,
    actions::REPLAY_MATCHING,
    actions::SKIP,
    actions::SUBSCRIPTION_PAUSE,
    actions::SUBSCRIPTION_RESUME,
    actions::SCHEDULE_PAUSE,
    actions::SCHEDULE_RESUME,
    actions::SCHEDULE_RUN,
];

/// Every screen refreshes on `admin:bus`.
pub fn key() -> Key {
    Key("admin:bus".to_owned())
}

const FILTER_FORM: &str = "bus_filter";
const APP: &str = "app";
const TOPIC: &str = "topic";
const KEY: &str = "key";
const CORRELATION: &str = "correlation";
const SUBSCRIPTION: &str = "subscription";
const STATUS: &str = "status";
const ANY: &str = "any";
const FIX_FIELDS: &str = "Please fix the highlighted fields.";

// --- Filters from and to routes ------------------------------------------------------------------

/// Percent-encodes a query value.
fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn with_query(path: &str, parts: &[(&str, Option<String>)]) -> String {
    let q: Vec<String> = parts
        .iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={}", enc(v))))
        .collect();
    if q.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", q.join("&"))
    }
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn valid_status(s: &Option<String>) -> bool {
    s.as_deref().is_none_or(|s| STATUSES.contains(&s))
}

fn valid_pattern(p: &Option<String>) -> bool {
    p.as_deref().is_none_or(names::is_pattern)
}

fn valid_app(a: &Option<String>) -> bool {
    a.as_deref().is_none_or(names::is_app)
}

/// The app in a route's query (`app`); `None` inside when there is none, `None` outside when it is
/// malformed (no such page).
pub fn app_filter(query: impl Fn(&str) -> Option<String>) -> Option<Option<String>> {
    let app = non_empty(query(APP));
    valid_app(&app).then_some(app)
}

/// The message filter in a route's query; `None` when a value is malformed (no such page).
pub fn message_filter(query: impl Fn(&str) -> Option<String>) -> Option<MessageFilter> {
    let parse_uuid = |name: &str| -> Option<Option<Uuid>> {
        match non_empty(query(name)) {
            None => Some(None),
            Some(s) => s.parse().ok().map(Some),
        }
    };
    let f = MessageFilter {
        app: non_empty(query(APP)),
        topic: non_empty(query(TOPIC)),
        key: non_empty(query(KEY)),
        correlation_id: parse_uuid(CORRELATION)?,
        subscription: non_empty(query(SUBSCRIPTION)),
        status: non_empty(query(STATUS)),
        before: parse_uuid("before")?,
    };
    (valid_app(&f.app) && valid_pattern(&f.topic) && valid_status(&f.status)).then_some(f)
}

/// The delivery filter in a route's query; `None` when a value is malformed.
pub fn delivery_filter(query: impl Fn(&str) -> Option<String>) -> Option<DeliveryFilter> {
    let before = match non_empty(query("before")) {
        None => None,
        Some(s) => Some(s.parse().ok()?),
    };
    let f = DeliveryFilter {
        app: non_empty(query(APP)),
        subscription: non_empty(query(SUBSCRIPTION)),
        status: non_empty(query(STATUS)),
        topic: non_empty(query(TOPIC)),
        before,
    };
    (valid_app(&f.app) && valid_pattern(&f.topic) && valid_status(&f.status)).then_some(f)
}

pub fn messages_route(f: &MessageFilter) -> String {
    with_query(
        &format!("{ROUTE}/messages"),
        &[
            (APP, f.app.clone()),
            (TOPIC, f.topic.clone()),
            (KEY, f.key.clone()),
            (CORRELATION, f.correlation_id.map(|u| u.to_string())),
            (SUBSCRIPTION, f.subscription.clone()),
            (STATUS, f.status.clone()),
            ("before", f.before.map(|u| u.to_string())),
        ],
    )
}

/// The overview, for every app or one.
pub fn overview_route(app: Option<&str>) -> String {
    with_query(ROUTE, &[(APP, app.map(str::to_owned))])
}

/// The schedules, for every app or one.
pub fn schedules_route(app: Option<&str>) -> String {
    with_query(
        &format!("{ROUTE}/schedules"),
        &[(APP, app.map(str::to_owned))],
    )
}

pub fn deliveries_route(f: &DeliveryFilter) -> String {
    with_query(
        &format!("{ROUTE}/deliveries"),
        &[
            (APP, f.app.clone()),
            (SUBSCRIPTION, f.subscription.clone()),
            (STATUS, f.status.clone()),
            (TOPIC, f.topic.clone()),
            ("before", f.before.map(|n| n.to_string())),
        ],
    )
}

// --- Formatting -------------------------------------------------------------------------------

fn rfc3339(t: OffsetDateTime) -> String {
    t.to_offset(time::UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(t)
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn when(t: OffsetDateTime) -> DisplayValue {
    DisplayValue::datetime(rfc3339(t), DateStyle::DateTime)
}

/// `2026-12-12 14:05:09` (UTC), for subtitles.
fn short(t: OffsetDateTime) -> String {
    t.to_offset(time::UtcOffset::UTC)
        .format(format_description!(
            "[year]-[month]-[day] [hour]:[minute]:[second]"
        ))
        .unwrap_or_default()
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

fn mono(s: impl Into<String>) -> Component {
    text(s).style(TextStyle::Mono).into()
}

fn tone(status: &str) -> Tone {
    match status {
        "done" => Tone::Positive,
        "dead" => Tone::Danger,
        "failed" => Tone::Warning,
        "running" | "pending" => Tone::Info,
        _ => Tone::Neutral,
    }
}

fn status_badge(status: &str) -> RowTrailing {
    RowTrailing::Badge {
        text: status.to_owned(),
        tone: tone(status),
    }
}

fn cut(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

/// Characters of an error shown in a list row.
const ROW_ERROR_CHARS: usize = 100;

fn every_text(secs: i64) -> String {
    match secs {
        s if s % 86_400 == 0 => format!("every {} d", s / 86_400),
        s if s % 3_600 == 0 => format!("every {} h", s / 3_600),
        s if s % 60 == 0 => format!("every {} min", s / 60),
        s => format!("every {s} s"),
    }
}

fn split_page<T>(mut rows: Vec<T>, page: usize) -> (Vec<T>, bool) {
    let more = rows.len() > page;
    rows.truncate(page);
    (rows, more)
}

fn page_limit(page: usize) -> i64 {
    i64::try_from(page).unwrap_or(i64::MAX).saturating_add(1)
}

// --- Screens ----------------------------------------------------------------------------------

fn subscription_row(s: &SubscriptionStats) -> Row {
    let mut parts = vec![s.pattern.clone()];
    if s.pending + s.running > 0 {
        parts.push(format!("{} waiting", s.pending + s.running));
    }
    if s.failed > 0 {
        parts.push(format!("{} retrying", s.failed));
    }
    if let Some(t) = s.last_done {
        parts.push(format!("last done {}", short(t)));
    }
    let r = row(s.name.clone())
        .icon(Icon::Inbox)
        .subtitle(parts.join(" · "))
        .action(Action::navigate(deliveries_route(&DeliveryFilter {
            subscription: Some(s.name.clone()),
            ..DeliveryFilter::default()
        })));
    let badge = if s.dead > 0 {
        Some((format!("{} dead", s.dead), Tone::Danger))
    } else if s.status == "paused" {
        Some(("Paused".to_owned(), Tone::Warning))
    } else if s.status == "retired" {
        Some(("Retired".to_owned(), Tone::Neutral))
    } else if s.failed > 0 {
        Some((format!("{} retrying", s.failed), Tone::Warning))
    } else {
        None
    };
    match badge {
        Some((text, tone)) => r.trailing(RowTrailing::Badge { text, tone }),
        None => r,
    }
}

fn replay_matching_button(label: &str, f: &DeliveryFilter, count_hint: Option<i64>) -> Button {
    let mut action = Action::call(actions::REPLAY_MATCHING)
        .param(STATUS, f.status.clone().unwrap_or_else(|| "dead".into()));
    if let Some(a) = &f.app {
        action = action.param(APP, a.clone());
    }
    if let Some(s) = &f.subscription {
        action = action.param(SUBSCRIPTION, s.clone());
    }
    if let Some(t) = &f.topic {
        action = action.param(TOPIC, t.clone());
    }
    let message = match count_hint {
        Some(n) => format!("{n} deliveries run again now, one more attempt each."),
        None => "Every matching delivery runs again now, one more attempt each.".to_owned(),
    };
    button(label, action)
        .icon(Icon::Refresh)
        .confirm(confirm("Retry them?", "Retry", "Cancel").message(message))
}

/// Rows choosing every app or one, the chosen one marked; each opens `route(app)`.
fn app_rows(
    apps: &[String],
    current: Option<&str>,
    route: impl Fn(Option<&str>) -> String,
) -> Vec<Component> {
    let mark = |r: Row, chosen: bool| {
        if chosen {
            r.trailing(RowTrailing::Badge {
                text: "Shown".to_owned(),
                tone: Tone::Info,
            })
        } else {
            r
        }
    };
    let mut rows: Vec<Component> = vec![
        mark(
            row("Every app")
                .icon(Icon::Grid)
                .action(Action::navigate(route(None))),
            current.is_none(),
        )
        .into(),
    ];
    rows.extend(apps.iter().map(|a| {
        mark(
            row(a.clone())
                .icon(Icon::Tag)
                .action(Action::navigate(route(Some(a)))),
            current == Some(a.as_str()),
        )
        .into()
    }));
    rows
}

/// `/admin?app`: every app's subscriptions, or one app's.
pub async fn overview(
    pool: &PgPool,
    app: Option<&str>,
    topics_shown: usize,
) -> Result<Screen, Error> {
    let subs = inspect::overview(pool, app).await?;
    let topics =
        inspect::topics(pool, app, i64::try_from(topics_shown).unwrap_or(i64::MAX)).await?;
    let apps = inspect::apps(pool).await?;
    let app_owned = app.map(str::to_owned);
    let dead: i64 = subs.iter().map(|s| s.dead).sum();
    let mut body: Vec<Component> = Vec::new();
    if dead > 0 {
        body.push(
            banner(
                Tone::Danger,
                format!("{dead} dead deliveries are waiting for you."),
            )
            .title("Dead letters")
            .button(replay_matching_button(
                "Retry all dead",
                &DeliveryFilter {
                    app: app_owned.clone(),
                    status: Some("dead".into()),
                    ..DeliveryFilter::default()
                },
                Some(dead),
            ))
            .into(),
        );
    }
    body.push(
        list(subs.iter().map(subscription_row).collect())
            .id("bus_subscriptions")
            .empty(
                empty_state("No subscriptions")
                    .icon(Icon::Inbox)
                    .message("Handlers the apps declare appear here."),
            )
            .into(),
    );
    let browse = |title: &str, icon: Icon, subtitle: &str, route: String| {
        row(title)
            .icon(icon)
            .subtitle(subtitle)
            .action(Action::navigate(route))
    };
    body.push(
        section(
            "Browse",
            ui![
                browse(
                    "Messages",
                    Icon::Search,
                    "Filter by app, topic, key, correlation or status",
                    messages_route(&MessageFilter {
                        app: app_owned.clone(),
                        ..MessageFilter::default()
                    })
                ),
                browse(
                    "Dead letters",
                    Icon::Error,
                    "Out of attempts or failed for good: retry or skip",
                    deliveries_route(&DeliveryFilter {
                        app: app_owned.clone(),
                        status: Some("dead".into()),
                        ..DeliveryFilter::default()
                    })
                ),
                browse(
                    "Retrying",
                    Icon::Refresh,
                    "Failed, waiting for their next attempt",
                    deliveries_route(&DeliveryFilter {
                        app: app_owned.clone(),
                        status: Some("failed".into()),
                        ..DeliveryFilter::default()
                    })
                ),
                browse(
                    "Schedules",
                    Icon::Clock,
                    "Pause, resume, run now",
                    schedules_route(app)
                ),
                browse(
                    "Admin log",
                    Icon::History,
                    "Replays, skips and pauses",
                    format!("{ROUTE}/log")
                ),
            ],
        )
        .into(),
    );
    if !topics.is_empty() {
        body.push(
            section(
                "Topics",
                topics
                    .iter()
                    .map(|t| {
                        row(t.topic.clone())
                            .icon(Icon::Tag)
                            .subtitle(format!(
                                "{} messages · last {}",
                                t.messages,
                                short(t.last_published)
                            ))
                            .action(Action::navigate(messages_route(&MessageFilter {
                                topic: Some(t.topic.clone()),
                                ..MessageFilter::default()
                            })))
                            .into()
                    })
                    .collect(),
            )
            .into(),
        );
    }
    body.push(section("Apps", app_rows(&apps, app, overview_route)).into());
    Ok(Screen::root("admin_bus", overview_route(app))
        .title(match app {
            Some(a) => format!("Bus · {a}"),
            None => "Bus".to_owned(),
        })
        .refresh_on([key()])
        .body(body))
}

fn status_choice(current: Option<&str>) -> Choice {
    let mut options = vec![option(ANY, "Any status")];
    options.extend(STATUSES.iter().map(|s| option(*s, *s)));
    choice(STATUS, "Status", options)
        .style(ChoiceStyle::Menu)
        .value(current.unwrap_or(ANY))
}

fn app_choice(apps: &[String], current: Option<&str>) -> Choice {
    let mut options = vec![option(ANY, "Every app")];
    options.extend(apps.iter().map(|a| option(a.as_str(), a.as_str())));
    choice(APP, "App", options)
        .style(ChoiceStyle::Menu)
        .value(current.unwrap_or(ANY))
}

fn filter_field(name: &str, label: &str, value: Option<&str>, help: &str) -> TextField {
    text_field(name, label)
        .value(value.unwrap_or_default())
        .autocapitalise(Autocapitalise::None)
        .help(help)
}

fn message_row(m: &inspect::MessageRow) -> Row {
    let mut parts = vec![short(m.published_at)];
    if let Some(k) = &m.key {
        parts.push(format!("key {k}"));
    }
    if m.available_at > m.published_at {
        parts.push(format!("due {}", short(m.available_at)));
    }
    if m.statuses.is_empty() {
        parts.push("no subscribers".into());
    } else {
        parts.push(m.statuses.join(", "));
    }
    let worst = ["dead", "failed", "running", "pending"]
        .into_iter()
        .find(|s| m.statuses.iter().any(|x| x == s));
    let r = row(m.topic.clone())
        .icon(Icon::Mail)
        .subtitle(parts.join(" · "))
        .action(Action::navigate(format!("{ROUTE}/messages/{}", m.id)));
    match worst {
        Some(s) => r.trailing(status_badge(s)),
        None => r,
    }
}

/// `/admin/messages?…`.
pub async fn messages(pool: &PgPool, f: &MessageFilter, page: usize) -> Result<Screen, Error> {
    let rows = inspect::messages(pool, f, page_limit(page)).await?;
    let (rows, more) = split_page(rows, page);
    let apps = inspect::apps(pool).await?;
    let filter = form(
        FILTER_FORM,
        ui![
            app_choice(&apps, f.app.as_deref()),
            filter_field(
                TOPIC,
                "Topic",
                f.topic.as_deref(),
                "A topic or pattern: store.order.*, store.grant.#"
            ),
            filter_field(
                KEY,
                "Key",
                f.key.as_deref(),
                "The ordering key, e.g. a user id"
            ),
            filter_field(
                CORRELATION,
                "Correlation id",
                f.correlation_id.map(|u| u.to_string()).as_deref(),
                "Everything about one order, rental…"
            ),
            filter_field(
                SUBSCRIPTION,
                "Subscription",
                f.subscription.as_deref(),
                "Only messages delivered to it, e.g. tiles.grants"
            ),
            status_choice(f.status.as_deref()),
            button(
                "Filter",
                Action::submit_form(actions::MESSAGES_FILTER, FILTER_FORM)
            )
            .icon(Icon::Filter),
        ],
    )
    .on_submit(Action::submit(actions::MESSAGES_FILTER));
    let mut l = list(rows.iter().map(message_row).collect())
        .id("bus_messages")
        .empty(
            empty_state("No messages")
                .icon(Icon::Inbox)
                .message("Nothing matches, or it is older than the retention."),
        );
    if more && let Some(last) = rows.last() {
        l = l.next(
            messages_route(&MessageFilter {
                before: Some(last.id),
                ..f.clone()
            }),
            3,
        );
    }
    let mut body: Vec<Component> = vec![filter.into()];
    if let Some(c) = f.correlation_id {
        body.push(
            link(
                "Show as a timeline",
                Action::navigate(format!("{ROUTE}/timeline/{c}")),
            )
            .into(),
        );
    }
    body.push(l.into());
    Ok(Screen::push("admin_bus_messages", messages_route(f))
        .title("Messages")
        .refresh_on([key()])
        .body(body))
}

fn delivery_row(d: &DeliveryRow) -> Row {
    let mut parts = vec![
        format!("#{}", d.id),
        short(d.created_at),
        format!("{} attempts", d.attempts),
    ];
    if d.status == "failed" || d.status == "pending" {
        parts.push(format!("next {}", short(d.next_attempt_at)));
    }
    if let Some(e) = &d.last_error {
        parts.push(cut(e, ROW_ERROR_CHARS));
    }
    row(format!("{} → {}", d.topic, d.subscription))
        .icon(Icon::Inbox)
        .subtitle(parts.join(" · "))
        .trailing(status_badge(&d.status))
        .action(Action::navigate(format!("{ROUTE}/deliveries/{}", d.id)))
}

/// `/admin/deliveries?…`.
pub async fn deliveries(pool: &PgPool, f: &DeliveryFilter, page: usize) -> Result<Screen, Error> {
    let rows = inspect::deliveries(pool, f, page_limit(page)).await?;
    let (rows, more) = split_page(rows, page);
    let apps = inspect::apps(pool).await?;
    let filter = form(
        FILTER_FORM,
        ui![
            app_choice(&apps, f.app.as_deref()),
            filter_field(
                SUBSCRIPTION,
                "Subscription",
                f.subscription.as_deref(),
                "A handler's name, e.g. tiles.grants"
            ),
            filter_field(
                TOPIC,
                "Topic",
                f.topic.as_deref(),
                "A topic or pattern: store.order.*, store.grant.#"
            ),
            status_choice(f.status.as_deref()),
            button(
                "Filter",
                Action::submit_form(actions::DELIVERIES_FILTER, FILTER_FORM)
            )
            .icon(Icon::Filter),
        ],
    )
    .on_submit(Action::submit(actions::DELIVERIES_FILTER));
    let mut l = list(rows.iter().map(delivery_row).collect())
        .id("bus_deliveries")
        .empty(
            empty_state("No deliveries")
                .icon(Icon::Check)
                .message("Nothing matches."),
        );
    if more && let Some(last) = rows.last() {
        l = l.next(
            deliveries_route(&DeliveryFilter {
                before: Some(last.id),
                ..f.clone()
            }),
            3,
        );
    }
    let mut footer: Vec<Component> = Vec::new();
    if matches!(f.status.as_deref(), Some("dead" | "failed")) && !rows.is_empty() {
        let label = if f.status.as_deref() == Some("dead") {
            "Retry all matching dead"
        } else {
            "Retry all matching now"
        };
        footer.push(replay_matching_button(label, f, None).into());
    }
    if let Some(name) = &f.subscription {
        let status = inspect::overview(pool, None)
            .await?
            .into_iter()
            .find(|s| &s.name == name)
            .map(|s| s.status);
        match status.as_deref() {
            Some("active") => {
                footer.push(
                    button(
                        "Pause subscription",
                        Action::call(actions::SUBSCRIPTION_PAUSE).param(SUBSCRIPTION, name.clone()),
                    )
                    .icon(Icon::Lock)
                    .confirm(confirm("Pause it?", "Pause", "Cancel").message(
                        "Its deliveries keep queueing but do not run until you resume it.",
                    ))
                    .into(),
                )
            }
            Some("paused") => footer.push(
                button(
                    "Resume subscription",
                    Action::call(actions::SUBSCRIPTION_RESUME).param(SUBSCRIPTION, name.clone()),
                )
                .icon(Icon::Refresh)
                .into(),
            ),
            _ => {}
        }
    }
    let title = match (&f.subscription, f.status.as_deref()) {
        (Some(s), _) => s.clone(),
        (None, Some("dead")) => "Dead letters".to_owned(),
        (None, Some("failed")) => "Retrying".to_owned(),
        _ => "Deliveries".to_owned(),
    };
    let title = match (&f.subscription, &f.app) {
        (None, Some(a)) => format!("{title} · {a}"),
        _ => title,
    };
    Ok(Screen::push("admin_bus_deliveries", deliveries_route(f))
        .title(title)
        .refresh_on([key()])
        .body(ui![filter, l])
        .footer(footer))
}

/// `/admin/messages/{id}`.
pub async fn message(pool: &PgPool, id: Uuid) -> Result<Option<Screen>, Error> {
    let Some(m) = inspect::message(pool, id).await? else {
        return Ok(None);
    };
    let mut kv = vec![
        (
            "Published by".to_owned(),
            DisplayValue::text(m.topic.split('.').next().unwrap_or_default().to_owned()),
        ),
        ("Topic".to_owned(), DisplayValue::text(m.topic.clone())),
        ("Published".to_owned(), when(m.published_at)),
    ];
    if m.available_at > m.published_at {
        kv.push(("Due".to_owned(), when(m.available_at)));
    }
    if let Some(k) = &m.key {
        kv.push(("Key".to_owned(), DisplayValue::text(k.clone())));
    }
    if let Some(k) = &m.dedup_key {
        kv.push(("Dedup key".to_owned(), DisplayValue::text(k.clone())));
    }
    kv.push((
        "Correlation".to_owned(),
        DisplayValue::text(m.correlation_id.to_string()),
    ));
    let mut links: Vec<Component> = vec![
        row("Timeline")
            .icon(Icon::History)
            .subtitle("Everything with this correlation id")
            .action(Action::navigate(format!(
                "{ROUTE}/timeline/{}",
                m.correlation_id
            )))
            .into(),
    ];
    if let Some(c) = m.causation_id {
        links.push(
            row("Caused by")
                .icon(Icon::Link)
                .subtitle(c.to_string())
                .action(Action::navigate(format!("{ROUTE}/messages/{c}")))
                .into(),
        );
    }
    let deliveries: Vec<Row> = m.deliveries.iter().map(delivery_row).collect();
    let private = m.headers.get(crate::message::PRIVATE) == Some(&true.into());
    let payload = if private {
        text("Private: it holds something that only its receiver may read.")
            .tone(TextTone::Secondary)
            .into()
    } else {
        mono(pretty(&m.payload))
    };
    let mut body: Vec<Component> = vec![
        key_value(kv).into(),
        section("Payload", vec![payload]).into(),
    ];
    if m.headers.as_object().is_some_and(|h| !h.is_empty()) {
        body.push(section("Headers", vec![mono(pretty(&m.headers))]).into());
    }
    body.push(
        section(
            "Deliveries",
            vec![
                list(deliveries)
                    .empty(
                        empty_state("No subscribers")
                            .icon(Icon::Inbox)
                            .message("No subscription matched this topic when it was published."),
                    )
                    .into(),
            ],
        )
        .into(),
    );
    body.push(group(links).into());
    Ok(Some(
        Screen::push("admin_bus_message", format!("{ROUTE}/messages/{id}"))
            .title(m.topic)
            .refresh_on([key()])
            .body(body),
    ))
}

/// `/admin/deliveries/{id}`.
pub async fn delivery(pool: &PgPool, id: i64) -> Result<Option<Screen>, Error> {
    let Some(detail) = inspect::delivery(pool, id).await? else {
        return Ok(None);
    };
    let d = &detail.delivery;
    let mut kv = vec![
        (
            "Subscription".to_owned(),
            DisplayValue::text(d.subscription.clone()),
        ),
        ("Topic".to_owned(), DisplayValue::text(d.topic.clone())),
        ("Status".to_owned(), DisplayValue::text(d.status.clone())),
        (
            "Attempts".to_owned(),
            DisplayValue::text(format!("{} of {}", d.attempts, detail.max_attempts)),
        ),
        ("Created".to_owned(), when(d.created_at)),
    ];
    if d.status == "pending" || d.status == "failed" {
        kv.push(("Next attempt".to_owned(), when(d.next_attempt_at)));
    }
    if let Some(t) = d.finished_at {
        kv.push(("Finished".to_owned(), when(t)));
    }
    if let Some(k) = &d.key {
        kv.push(("Key".to_owned(), DisplayValue::text(k.clone())));
    }
    if detail.subscription_status != "active" {
        kv.push((
            "Subscription status".to_owned(),
            DisplayValue::text(detail.subscription_status.clone()),
        ));
    }
    let mut body: Vec<Component> = vec![key_value(kv).into()];
    if let Some(e) = &d.last_error {
        body.push(
            section(
                "Last error",
                ui![text(e.clone())
                    .style(TextStyle::Mono)
                    .tone(TextTone::Danger)],
            )
            .into(),
        );
    }
    if let Some(r) = &d.result {
        body.push(section("Result", vec![mono(pretty(r))]).into());
    }
    let attempts: Vec<Row> = detail
        .attempts
        .iter()
        .map(|a| {
            let outcome = a.outcome.clone().unwrap_or_else(|| "running".into());
            let mut parts = vec![short(a.started_at)];
            if let Some(f) = a.finished_at {
                let ms = (f - a.started_at).whole_milliseconds();
                parts.push(format!("{ms} ms"));
            }
            parts.push(a.worker.clone());
            if let Some(e) = &a.error {
                parts.push(cut(e, ROW_ERROR_CHARS));
            }
            let t = match outcome.as_str() {
                "done" => Tone::Positive,
                "skipped" => Tone::Neutral,
                "running" => Tone::Info,
                "fatal" => Tone::Danger,
                _ => Tone::Warning,
            };
            row(format!("Attempt {}", a.n))
                .icon(Icon::Clock)
                .subtitle(parts.join(" · "))
                .trailing(RowTrailing::Badge {
                    text: outcome,
                    tone: t,
                })
        })
        .collect();
    body.push(section("Attempts", vec![list(attempts).into()]).into());
    body.push(
        group(ui![
            row("Message")
                .icon(Icon::Mail)
                .subtitle(d.message_id.to_string())
                .action(Action::navigate(format!(
                    "{ROUTE}/messages/{}",
                    d.message_id
                ))),
            row("All of this subscription")
                .icon(Icon::Inbox)
                .action(Action::navigate(deliveries_route(&DeliveryFilter {
                    subscription: Some(d.subscription.clone()),
                    ..DeliveryFilter::default()
                }))),
        ])
        .into(),
    );
    let mut footer: Vec<Component> = Vec::new();
    if d.status == "dead" || d.status == "failed" {
        footer.push(
            button(
                "Retry now",
                Action::call(actions::REPLAY).param("delivery_id", id.to_string()),
            )
            .primary()
            .icon(Icon::Refresh)
            .into(),
        );
    }
    if matches!(d.status.as_str(), "pending" | "failed" | "dead") {
        footer.push(
            button(
                "Skip",
                Action::call(actions::SKIP).param("delivery_id", id.to_string()),
            )
            .destructive()
            .icon(Icon::Close)
            .confirm(
                confirm("Skip this delivery?", "Skip", "Cancel")
                    .message(
                        "Its handler will not run for this message. Later messages with the same \
                         key are unblocked.",
                    )
                    .destructive(),
            )
            .into(),
        );
    }
    Ok(Some(
        Screen::push("admin_bus_delivery", format!("{ROUTE}/deliveries/{id}"))
            .title(format!("Delivery #{id}"))
            .refresh_on([key()])
            .body(body)
            .footer(footer),
    ))
}

/// `/admin/timeline/{correlation}`.
pub async fn timeline(pool: &PgPool, correlation: Uuid, max_rows: usize) -> Result<Screen, Error> {
    let rows = inspect::timeline(
        pool,
        correlation,
        i64::try_from(max_rows).unwrap_or(i64::MAX),
    )
    .await?;
    let items: Vec<Row> = rows
        .iter()
        .map(|r| match (&r.subscription, r.delivery_id) {
            (Some(sub), Some(d)) => {
                let what = match (r.attempt, &r.outcome) {
                    (Some(n), Some(o)) => format!("attempt {n}: {o}"),
                    (Some(n), None) => format!("attempt {n}: running"),
                    (None, _) => r.delivery_status.clone().unwrap_or_default(),
                };
                let mut subtitle = format!("{} · {what}", short(r.at));
                if let Some(e) = &r.error {
                    subtitle.push_str(&format!(" · {}", cut(e, ROW_ERROR_CHARS)));
                }
                let row = row(format!("{} → {sub}", r.topic))
                    .icon(Icon::ChevronRight)
                    .subtitle(subtitle)
                    .action(Action::navigate(format!("{ROUTE}/deliveries/{d}")))
                    .indent(1);
                match &r.delivery_status {
                    Some(s) => row.trailing(status_badge(s)),
                    None => row,
                }
            }
            _ => row(r.topic.clone())
                .icon(Icon::Mail)
                .subtitle(format!("{} · published, no subscribers", short(r.at)))
                .action(Action::navigate(format!(
                    "{ROUTE}/messages/{}",
                    r.message_id
                ))),
        })
        .collect();
    // Messages that had deliveries get a heading row too.
    let mut with_headings: Vec<Row> = Vec::new();
    let mut last_message = None;
    for (r, item) in rows.iter().zip(items) {
        if r.delivery_id.is_some() && last_message != Some(r.message_id) {
            with_headings.push(
                row(r.topic.clone())
                    .icon(Icon::Mail)
                    .subtitle(format!("published {}", short(r.at)))
                    .action(Action::navigate(format!(
                        "{ROUTE}/messages/{}",
                        r.message_id
                    ))),
            );
        }
        last_message = Some(r.message_id);
        with_headings.push(item);
    }
    Ok(Screen::push(
        "admin_bus_timeline",
        format!("{ROUTE}/timeline/{correlation}"),
    )
    .title("Timeline")
    .refresh_on([key()])
    .body(ui![
        caption(format!("Correlation {correlation}")),
        list(with_headings).empty(
            empty_state("Nothing here")
                .icon(Icon::History)
                .message("No message has this correlation id, or it is older than the retention.")
        ),
    ]))
}

fn schedule_when(s: &ScheduleRow) -> String {
    match (s.every_secs, s.run_at) {
        (Some(e), _) => every_text(e),
        (None, Some(t)) => format!("once at {}", short(t)),
        _ => String::new(),
    }
}

/// `/admin/schedules?app`.
pub async fn schedules(pool: &PgPool, app: Option<&str>) -> Result<Screen, Error> {
    let rows = inspect::schedules(pool, app).await?;
    let apps = inspect::apps(pool).await?;
    let items: Vec<Row> = rows
        .iter()
        .map(|s| {
            let next = match s.next_run_at {
                Some(t) if !s.paused => format!("next {}", short(t)),
                Some(_) => "paused".to_owned(),
                None => "finished".to_owned(),
            };
            let r = row(s.name.clone())
                .icon(Icon::Clock)
                .subtitle(format!("{} · {} · {next}", s.topic, schedule_when(s)))
                .action(Action::navigate(format!("{ROUTE}/schedules/{}", s.name)));
            if s.paused {
                r.trailing(RowTrailing::Badge {
                    text: "Paused".into(),
                    tone: Tone::Warning,
                })
            } else {
                r
            }
        })
        .collect();
    Ok(Screen::push("admin_bus_schedules", schedules_route(app))
        .title(match app {
            Some(a) => format!("Schedules · {a}"),
            None => "Schedules".to_owned(),
        })
        .refresh_on([key()])
        .body(ui![
            list(items).empty(
                empty_state("No schedules")
                    .icon(Icon::Clock)
                    .message("Schedules the apps declare, or create at run time, appear here.")
            ),
            section("Apps", app_rows(&apps, app, schedules_route)),
        ]))
}

/// `/admin/schedules/{name}`.
pub async fn schedule(pool: &PgPool, name: &str) -> Result<Option<Screen>, Error> {
    let Some(s) = inspect::schedule(pool, name).await? else {
        return Ok(None);
    };
    let mut kv = vec![
        ("App".to_owned(), DisplayValue::text(s.app.clone())),
        ("Topic".to_owned(), DisplayValue::text(s.topic.clone())),
        ("Runs".to_owned(), DisplayValue::text(schedule_when(&s))),
        (
            "Declared".to_owned(),
            DisplayValue::text(if s.source == "code" {
                "in code"
            } else {
                "at run time"
            }),
        ),
        (
            "State".to_owned(),
            DisplayValue::text(if s.paused { "Paused" } else { "Running" }),
        ),
    ];
    if let Some(t) = s.next_run_at {
        kv.push(("Next run".to_owned(), when(t)));
    }
    if let Some(t) = s.last_run_at {
        kv.push(("Last run".to_owned(), when(t)));
    }
    let mut footer: Vec<Component> = Vec::new();
    if s.paused {
        footer.push(
            button(
                "Resume",
                Action::call(actions::SCHEDULE_RESUME).param("schedule", s.name.clone()),
            )
            .primary()
            .icon(Icon::Refresh)
            .into(),
        );
    } else {
        footer.push(
            button(
                "Run now",
                Action::call(actions::SCHEDULE_RUN).param("schedule", s.name.clone()),
            )
            .primary()
            .icon(Icon::Refresh)
            .into(),
        );
        footer.push(
            button(
                "Pause",
                Action::call(actions::SCHEDULE_PAUSE).param("schedule", s.name.clone()),
            )
            .icon(Icon::Lock)
            .into(),
        );
    }
    Ok(Some(
        Screen::push(
            "admin_bus_schedule",
            format!("{ROUTE}/schedules/{}", s.name),
        )
        .title(s.name.clone())
        .refresh_on([key()])
        .body(ui![
            key_value(kv),
            section("Payload", vec![mono(pretty(&s.payload))]),
            group(ui![row("Messages it published").icon(Icon::Mail).action(
                Action::navigate(messages_route(&MessageFilter {
                    topic: Some(s.topic.clone()),
                    ..MessageFilter::default()
                }))
            )]),
        ])
        .footer(footer),
    ))
}

/// `/admin/log?before`.
pub async fn log(pool: &PgPool, before: Option<i64>, page: usize) -> Result<Screen, Error> {
    let rows = inspect::admin_log(pool, before, page_limit(page)).await?;
    let (rows, more) = split_page(rows, page);
    let route = with_query(
        &format!("{ROUTE}/log"),
        &[("before", before.map(|b| b.to_string()))],
    );
    let items: Vec<Row> = rows
        .iter()
        .map(|e| {
            let mut subtitle = format!("{} · {} · {}", short(e.at), e.actor, e.target);
            if let Some(n) = &e.note {
                subtitle.push_str(&format!(" · {n}"));
            }
            row(e.action.clone()).icon(Icon::History).subtitle(subtitle)
        })
        .collect();
    let mut l = list(items).id("bus_log").empty(
        empty_state("Nothing yet")
            .icon(Icon::History)
            .message("Replays, skips and pauses are recorded here."),
    );
    if more && let Some(last) = rows.last() {
        l = l.next(
            with_query(
                &format!("{ROUTE}/log"),
                &[("before", Some(last.id.to_string()))],
            ),
            3,
        );
    }
    Ok(Screen::push("admin_bus_log", route)
        .title("Bus admin log")
        .refresh_on([key()])
        .body(ui![l]))
}

// --- Actions ----------------------------------------------------------------------------------

fn value(values: &Params, name: &str) -> Option<String> {
    match values.get(name) {
        Some(FormValue::Text(s)) => non_empty(Some(s.clone())),
        _ => None,
    }
}

fn status_value(values: &Params) -> Option<String> {
    value(values, STATUS).filter(|s| s != ANY)
}

fn app_value(values: &Params) -> Option<String> {
    value(values, APP).filter(|s| s != ANY)
}

fn invalid(field: &str, message: &str) -> ActionResult {
    ActionResult::invalid([(field.to_owned(), message.to_owned())], FIX_FIELDS)
}

fn gone(what: &str) -> ActionResult {
    ActionResult::error(
        "not_found",
        format!("That {what} changed meanwhile or no longer exists."),
    )
}

fn done(toast: impl Into<String>) -> ActionResult {
    ActionResult::ok()
        .toast(toast, Tone::Positive)
        .invalidate([key()])
}

/// Runs bus action `id` for `actor` (who goes in the admin log); `None` when `id` is not a bus action.
/// The app checks the caller's permission for `id` first.
pub async fn action(
    pool: &PgPool,
    actor: &str,
    id: &str,
    values: &Params,
) -> Result<Option<ActionResult>, Error> {
    let delivery_id = || value(values, "delivery_id").and_then(|s| s.parse::<i64>().ok());
    let schedule = || value(values, "schedule");
    let r = match id {
        actions::MESSAGES_FILTER => {
            let topic = value(values, TOPIC);
            if !valid_pattern(&topic) {
                return Ok(Some(invalid(
                    TOPIC,
                    "Use a topic like store.order.paid, or a pattern like store.order.*.",
                )));
            }
            let correlation_id = match value(values, CORRELATION) {
                None => None,
                Some(s) => match s.parse() {
                    Ok(u) => Some(u),
                    Err(_) => {
                        return Ok(Some(invalid(CORRELATION, "That is not a correlation id.")));
                    }
                },
            };
            let app = app_value(values);
            if !valid_app(&app) {
                return Ok(Some(invalid(APP, "That is not an app.")));
            }
            let f = MessageFilter {
                app,
                topic,
                key: value(values, KEY),
                correlation_id,
                subscription: value(values, SUBSCRIPTION),
                status: status_value(values),
                before: None,
            };
            ActionResult::ok().then(Action::navigate_as(
                messages_route(&f),
                Presentation::Replace,
            ))
        }
        actions::DELIVERIES_FILTER => {
            let topic = value(values, TOPIC);
            if !valid_pattern(&topic) {
                return Ok(Some(invalid(
                    TOPIC,
                    "Use a topic like store.order.paid, or a pattern like store.order.*.",
                )));
            }
            let app = app_value(values);
            if !valid_app(&app) {
                return Ok(Some(invalid(APP, "That is not an app.")));
            }
            let f = DeliveryFilter {
                app,
                subscription: value(values, SUBSCRIPTION),
                status: status_value(values),
                topic,
                before: None,
            };
            ActionResult::ok().then(Action::navigate_as(
                deliveries_route(&f),
                Presentation::Replace,
            ))
        }
        actions::REPLAY => match delivery_id() {
            Some(d) if ops::replay(pool, actor, d, None).await? => done("It runs again now."),
            _ => gone("delivery"),
        },
        actions::SKIP => match delivery_id() {
            Some(d) if ops::skip(pool, actor, d, None).await? => done("Skipped."),
            _ => gone("delivery"),
        },
        actions::REPLAY_MATCHING => {
            let f = DeliveryFilter {
                app: app_value(values),
                subscription: value(values, SUBSCRIPTION),
                status: status_value(values),
                topic: value(values, TOPIC),
                before: None,
            };
            if !matches!(f.status.as_deref(), Some("dead" | "failed"))
                || !valid_pattern(&f.topic)
                || !valid_app(&f.app)
            {
                return Ok(Some(ActionResult::error(
                    "bad_filter",
                    "Only dead or retrying deliveries can be retried.",
                )));
            }
            match ops::replay_matching(pool, actor, &f).await? {
                0 => ActionResult::ok()
                    .toast("Nothing to retry.", Tone::Neutral)
                    .invalidate([key()]),
                1 => done("1 delivery runs again now."),
                n => done(format!("{n} deliveries run again now.")),
            }
        }
        actions::SUBSCRIPTION_PAUSE | actions::SUBSCRIPTION_RESUME => {
            let pause = id == actions::SUBSCRIPTION_PAUSE;
            match value(values, SUBSCRIPTION) {
                Some(s) if ops::set_subscription_paused(pool, actor, &s, pause).await? => {
                    done(if pause { "Paused." } else { "Resumed." })
                }
                _ => gone("subscription"),
            }
        }
        actions::SCHEDULE_PAUSE | actions::SCHEDULE_RESUME => {
            let pause = id == actions::SCHEDULE_PAUSE;
            match schedule() {
                Some(s) if ops::set_schedule_paused(pool, actor, &s, pause).await? => {
                    done(if pause { "Paused." } else { "Resumed." })
                }
                _ => gone("schedule"),
            }
        }
        actions::SCHEDULE_RUN => match schedule() {
            Some(s) if ops::run_schedule_now(pool, actor, &s).await? => {
                done("It runs within a second.")
            }
            _ => gone("schedule"),
        },
        _ => return Ok(None),
    };
    Ok(Some(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_round_trip_through_routes() {
        let f = MessageFilter {
            app: None,
            topic: Some("order.*".into()),
            key: Some("user 1&2".into()),
            correlation_id: Some(Uuid::nil()),
            subscription: None,
            status: Some("dead".into()),
            before: None,
        };
        let route = messages_route(&f);
        assert_eq!(
            route,
            "/admin/messages?topic=order.%2A&key=user%201%262&correlation=00000000-0000-0000-0000-000000000000&status=dead"
        );
        let query: std::collections::BTreeMap<&str, String> = [
            ("topic", "order.*"),
            ("key", "user 1&2"),
            ("correlation", "00000000-0000-0000-0000-000000000000"),
            ("status", "dead"),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_owned()))
        .collect();
        assert_eq!(message_filter(|k| query.get(k).cloned()), Some(f));
        assert_eq!(
            message_filter(|k| (k == "status").then(|| "nope".into())),
            None
        );
        assert_eq!(
            message_filter(|k| (k == "topic").then(|| "a.#.b".into())),
            None
        );
        assert_eq!(
            delivery_filter(|k| (k == "before").then(|| "x".into())),
            None
        );
        assert_eq!(
            deliveries_route(&DeliveryFilter::default()),
            "/admin/deliveries"
        );
        assert_eq!(
            deliveries_route(&DeliveryFilter {
                app: Some("tiles".into()),
                status: Some("dead".into()),
                ..DeliveryFilter::default()
            }),
            "/admin/deliveries?app=tiles&status=dead"
        );
        assert_eq!(app_filter(|_| Some("Tiles!".into())), None);
        assert_eq!(
            app_filter(|_| Some("tiles".into())),
            Some(Some("tiles".into()))
        );
        assert_eq!(overview_route(None), "/admin");
    }

    #[test]
    fn every_reads_naturally() {
        assert_eq!(every_text(60), "every 1 min");
        assert_eq!(every_text(90), "every 90 s");
        assert_eq!(every_text(7200), "every 2 h");
        assert_eq!(every_text(86_400), "every 1 d");
    }
}
