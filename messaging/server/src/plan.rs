//! Inside messaging (messaging/docs/messaging.md §7.2): `message-plan` turns a requested message into an inbox
//! item and one dispatch per external channel; `dispatch-send.<channel>` sends a queued dispatch through
//! the channel's connector.
//!
//! **Plan** (`messaging.message.requested`, key = the user id): the person's facts from identity (unknown or
//! suspended: `skipped`; never signed in: `skipped` unless the template reaches such people), the
//! parameters checked again, the newest valid copy (the CMS never sent any: the compiled seed; none valid: retried, then dead and replayable), the
//! names of `user` parameters, rendering, the inbox item, and per external channel: on, an address,
//! consent and caps ([`decide`]) → a dispatch `queued` (and `messaging.dispatch.send.<channel>`) or `skipped` with
//! the reason. The message becomes `planned` with its copy revision.
//!
//! Before queueing, a channel's `allow_only` (staging) and suppressions are checked for every category,
//! and non-transactional emails get the person's unsubscribe link (none without the secret: skipped).
//! A device notification has neither an address nor such a link; its app and route are checked once the
//! parameters are in.
//!
//! Campaign messages ([`crate::campaigns`]): a cancelled campaign's are skipped; their dispatches go to
//! `messaging.dispatch.send.<channel>.bulk`; an admin's test is marked `[test]` and, like a transactional message,
//! skips consent and caps (never `allow_only` or suppressions).
//!
//! **Send** (`messaging.dispatch.send.<channel>`, key = `user:channel`): the address as identity has it now (and
//! not suppressed), the sender of the template's app, the connector's outcome: `sent` (provider id), `failed` (permanent, or the bus's attempts ran out) or
//! retried. A bus message the connector hands back (the device channel's `messaging.device.notify`) is published in
//! the same transaction. The rendered content is cleared once the dispatch is final, except a sent device
//! notification's (a line or two, for the admin); the `dev` connector's is kept in `dev_outbox`.

use std::collections::BTreeMap;

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    cms,
    connectors::{self, Address, Content, Outgoing, SendError},
    copy::{REF_PREFIX, parse_seed, seed},
    identity::{IdentityError, Person},
    jobs::{Services, services},
    render::{self, Email, Site},
    suppressions::{self, Suppress},
    templates::{Category, Channel, params},
    unsubscribe::{self, Unsubscribe},
};

/// Topic of a queued dispatch on `channel`: `messaging.dispatch.send.email`.
pub fn send_topic(channel: Channel) -> String {
    format!("messaging.dispatch.send.{}", channel.as_str())
}

/// Topic of a queued campaign dispatch on `channel`: `messaging.dispatch.send.email.bulk`, its own subscription.
pub fn bulk_send_topic(channel: Channel) -> String {
    format!("messaging.dispatch.send.{}.bulk", channel.as_str())
}

/// What marks an admin's test in the inbox title and the email's subject.
pub const TEST_MARK: &str = "[test] ";

fn retry_identity(e: IdentityError) -> HandlerError {
    HandlerError::retry(e)
}

#[derive(Deserialize)]
struct Requested {
    message_id: Uuid,
}

async fn skip_message(
    conn: &mut PgConnection,
    id: Uuid,
    reason: &str,
) -> Result<HandlerResult, sqlx::Error> {
    sqlx::query!(
        "UPDATE messages SET status = 'skipped', skip_reason = $2, planned_at = now(), address = NULL,
                params = CASE WHEN address IS NULL THEN params ELSE '{}' END
          WHERE id = $1",
        id,
        reason
    )
    .execute(conn)
    .await?;
    Ok(Ok(Outcome::done_with(json!({ "skipped": reason }))))
}

/// `messaging.message.requested` → `message-plan`.
pub async fn message_plan(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let Requested { message_id } = msg.payload_as()?;
    let s = services(ctx)?;
    let Some(m) = sqlx::query!(
        r#"SELECT m.address, m.template, m.user_id, m.params, m.category, m.inviter, m.status, m.campaign_id,
                  m.test, c.status AS "campaign_status?"
             FROM messages m LEFT JOIN campaigns c ON c.id = m.campaign_id
            WHERE m.id = $1 FOR UPDATE OF m"#,
        message_id
    )
    .fetch_optional(ctx.tx())
    .await?
    else {
        return Ok(Outcome::Skip("no such message (erased?)".into()));
    };
    if m.status != "requested" {
        return Ok(Outcome::Skip(format!("already {}", m.status)));
    }
    if m.campaign_status.as_deref() == Some("cancelled") && !m.test {
        return skip_message(ctx.tx(), message_id, "the campaign was cancelled").await?;
    }
    let Some(t) = s.templates.get(&m.template) else {
        return skip_message(ctx.tx(), message_id, "the template no longer exists").await?;
    };
    let Some(person) = recipient(&s, m.user_id, m.address.as_deref()).await? else {
        return skip_message(ctx.tx(), message_id, "identity does not know this person").await?;
    };
    if !person.active() {
        return skip_message(ctx.tx(), message_id, "the person is suspended").await?;
    }
    if m.address.is_none() && !person.signed_in() && !t.reach_never_signed_in {
        return skip_message(
            ctx.tx(),
            message_id,
            "the person has never signed in, and this template does not reach such people",
        )
        .await?;
    }
    let given = match &m.params {
        Value::Object(o) => o.clone(),
        _ => serde_json::Map::new(),
    };
    let values = match t.check_params(&given, s.config.public_host()) {
        Ok(v) => v,
        Err(problems) => {
            let reason = format!(
                "the parameters no longer suit the template: {}",
                problems.join(" ")
            );
            return skip_message(ctx.tx(), message_id, &reason).await?;
        }
    };
    let (fields, copy) = match cms::in_use(&mut *ctx.tx(), &t.id).await? {
        Some(c) => (c.fields, Some((c.document_id, c.rev))),
        // The CMS has never sent any (a release just before `cms seed`): the words it would seed.
        None if !cms::has_any(&mut *ctx.tx(), &t.id).await? && !seed(&t.id).is_empty() => {
            (parse_seed(seed(&t.id)).map_err(HandlerError::fatal)?, None)
        }
        None => {
            return Err(HandlerError::retry(format!(
                "no valid copy for {} yet (a messaging.copy document named {REF_PREFIX}{})",
                t.id, t.id
            )));
        }
    };
    let mut names = BTreeMap::new();
    for id in params::users(&values) {
        if let Some(p) = s.identity.person(id).await.map_err(retry_identity)?
            && let Some(n) = p.display_name()
        {
            names.insert(id, n.to_owned());
        }
    }
    let mut rendered = render::render(
        t,
        &fields,
        &values,
        &names,
        Site {
            origin: &s.config.public_origin,
            host: s.config.public_host(),
            help: &s.config.help_url(),
        },
    );
    if m.test {
        rendered.inbox.title = format!("{TEST_MARK}{}", rendered.inbox.title);
        if let Some(e) = &mut rendered.email {
            e.subject = format!("{TEST_MARK}{}", e.subject);
        }
        if let Some(Ok(n)) = &mut rendered.device {
            n.title = render::device::shortened(
                &format!("{TEST_MARK}{}", n.title),
                s.config.limits.messaging.device.title_chars,
            );
        }
    }
    let body = serde_json::to_value(&rendered.inbox.body).map_err(HandlerError::fatal)?;
    // An address has no inbox.
    sqlx::query!(
        "INSERT INTO inbox_items (id, message_id, user_id, app, title, body, link, category, before_sign_in)
         SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9 WHERE $10
         ON CONFLICT (message_id) DO NOTHING",
        Uuid::now_v7(),
        message_id,
        m.user_id,
        t.app(),
        rendered.inbox.title,
        body,
        rendered.inbox.link,
        t.category.as_str(),
        !person.signed_in(),
        m.address.is_none(),
    )
    .execute(&mut *ctx.tx())
    .await?;
    let facts = Facts {
        message_id,
        user: m.user_id,
        category: t.category,
        inviter: m.inviter.as_deref(),
        person: &person,
        test: m.test,
    };
    let mut dispatches = Vec::new();
    for &channel in &t.external {
        let address = address(channel, m.user_id, &person);
        let content = match channel {
            Channel::Inbox => None,
            Channel::Email => rendered
                .email
                .clone()
                .map(|e| email_content(&s, m.user_id, t.category, e)),
            Channel::Device => rendered.device.clone().map(|n| n.map(Content::Device)),
        }
        .unwrap_or_else(|| Err("nothing rendered for this channel".to_owned()));
        let decision = match (&content, s.connectors.get(channel)) {
            (_, None) => Err("channel off".to_owned()),
            (Err(why), Some(_)) => Err(why.clone()),
            (Ok(_), Some(_)) => decide(ctx.tx(), &s, channel, &facts, &address).await?,
        };
        let id = Uuid::now_v7();
        let (status, reason) = match &decision {
            Ok(()) => ("queued", None),
            Err(r) => ("skipped", Some(r.as_str())),
        };
        let content_json = match (&decision, &content) {
            (Ok(()), Ok(c)) => Some(serde_json::to_value(c).map_err(HandlerError::fatal)?),
            _ => None,
        };
        sqlx::query!(
            "INSERT INTO dispatches (id, message_id, channel, connector, status, reason,
                                     address_masked, address_hash, content, final_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     CASE WHEN $5 = 'skipped' THEN now() END)",
            id,
            message_id,
            channel.as_str(),
            s.connectors.get(channel).map(|c| c.id().to_owned()),
            status,
            reason,
            address.masked(),
            address.hash(),
            content_json,
        )
        .execute(&mut *ctx.tx())
        .await?;
        if decision.is_ok() {
            let topic = if m.campaign_id.is_some() {
                bulk_send_topic(channel)
            } else {
                send_topic(channel)
            };
            ctx.publish(
                bus::Message::new(topic, json!({ "dispatch_id": id }))
                    .key(format!("{}:{}", m.user_id, channel.as_str()))
                    .dedup(format!("send:{id}")),
            )
            .await?;
        }
        dispatches.push(json!({ "channel": channel.as_str(), "status": status, "reason": reason }));
    }
    let waits = dispatches.iter().any(|d| d["status"] == "queued");
    sqlx::query!(
        "UPDATE messages SET status = 'planned', planned_at = now(), copy_document = $2, copy_rev = $3,
                address = CASE WHEN $4 THEN address END,
                params = CASE WHEN $4 OR address IS NULL THEN params ELSE '{}' END
          WHERE id = $1",
        message_id,
        copy.map(|(document, _)| document),
        copy.map(|(_, rev)| rev),
        waits
    )
    .execute(&mut *ctx.tx())
    .await?;
    Ok(Outcome::done_with(json!({
        "copy_rev": copy.map(|(_, rev)| rev),
        "inbox": m.address.is_none(),
        "dispatches": dispatches,
    })))
}

/// Who a message is for: the person as identity has them, or whoever reads `address`.
async fn recipient(
    s: &Services,
    user: Uuid,
    address: Option<&str>,
) -> Result<Option<Person>, HandlerError> {
    match address {
        None => s.identity.person(user).await.map_err(retry_identity),
        Some(email) => Ok(Some(Person::at(user, email))),
    }
}

/// Where `channel` reaches the person.
fn address(channel: Channel, user: Uuid, person: &Person) -> Address {
    match channel {
        Channel::Device => Address::Devices(user),
        Channel::Email | Channel::Inbox => Address::Email(person.email.clone()),
    }
}

/// The email as it goes out: a non-transactional one carries the person's unsubscribe link, and without
/// a secret none can.
fn email_content(
    s: &Services,
    user: Uuid,
    category: Category,
    mut email: Email,
) -> Result<Content, String> {
    if category != Category::Transactional {
        let u = Unsubscribe {
            user,
            category,
            channel: Channel::Email,
        };
        let token = s
            .config
            .unsubscribe_secret()
            .and_then(|secret| unsubscribe::token(secret, u, unsubscribe::today()))
            .ok_or("no unsubscribe link (the [unsubscribe] secret is off)")?;
        let url = unsubscribe::url(&s.config.public_origin, &token);
        render::email::with_unsubscribe(&mut email, &url);
    }
    Ok(Content::Email(email))
}

/// What [`decide`] looks at.
struct Facts<'a> {
    message_id: Uuid,
    user: Uuid,
    category: Category,
    inviter: Option<&'a str>,
    person: &'a Person,
    /// An admin's test: sent whatever the person's preferences and caps.
    test: bool,
}

/// Consent and caps for one external channel (§6): `Ok` to queue, or why not.
async fn decide(
    conn: &mut PgConnection,
    s: &Services,
    channel: Channel,
    f: &Facts<'_>,
    address: &Address,
) -> Result<Result<(), String>, sqlx::Error> {
    let limits = &s.config.limits.messaging;
    let (category, ch) = (f.category.as_str(), channel.as_str());
    if let Some(only) = s.config.channels.get(ch).map(|c| &c.allow_only)
        && !only.is_empty()
        && !only.contains(&f.user)
    {
        return Ok(Err("not on this channel's allow_only (staging)".into()));
    }
    if suppressions::is_suppressed(&mut *conn, ch, &address.hash()).await? {
        return Ok(Err("the address is suppressed".into()));
    }
    if f.category == Category::Transactional || f.test {
        return Ok(Ok(()));
    }
    if f.category == Category::Invitation && f.person.signed_in() {
        return Ok(Err(
            "invitations are emailed only to people who never signed in".into(),
        ));
    }
    let chosen = sqlx::query_scalar!(
        "SELECT enabled FROM preferences WHERE user_id = $1 AND category = $2 AND channel = $3",
        f.user,
        category,
        ch
    )
    .fetch_optional(&mut *conn)
    .await?;
    if !chosen.unwrap_or_else(|| s.config.consent_default(category, ch)) {
        return Ok(Err(match (chosen, f.category) {
            (None, Category::Marketing) => "no opt-in for marketing".to_owned(),
            (None, _) => format!("{category} {ch} is off by default"),
            (Some(_), _) => format!("turned off by the person ({category}, {ch})"),
        }));
    }
    if f.category == Category::Invitation {
        let since = OffsetDateTime::now_utc() - Duration::days(limits.invitation_window_days);
        let sent = sqlx::query_scalar!(
            r#"SELECT count(*) AS "n!" FROM dispatches d JOIN messages m ON m.id = d.message_id
                WHERE m.user_id = $1 AND m.category = 'invitation' AND d.channel = $2
                  AND d.status <> 'skipped' AND d.queued_at > $3 AND m.id <> $4"#,
            f.user,
            ch,
            since,
            f.message_id
        )
        .fetch_one(&mut *conn)
        .await?;
        if sent >= limits.invitations_per_person {
            return Ok(Err(format!(
                "invitation cap: {} in {} days",
                limits.invitations_per_person, limits.invitation_window_days
            )));
        }
        if let Some(inviter) = f.inviter {
            let again = sqlx::query_scalar!(
                r#"SELECT EXISTS (
                     SELECT 1 FROM dispatches d JOIN messages m ON m.id = d.message_id
                      WHERE m.user_id = $1 AND m.inviter = $2 AND m.category = 'invitation'
                        AND d.channel = $3 AND d.status <> 'skipped' AND m.id <> $4) AS "x!""#,
                f.user,
                inviter,
                ch,
                f.message_id
            )
            .fetch_one(&mut *conn)
            .await?;
            if again {
                return Ok(Err("already invited by the same person".into()));
            }
        }
    }
    let since = OffsetDateTime::now_utc() - Duration::days(1);
    let today = sqlx::query_scalar!(
        r#"SELECT count(*) AS "n!" FROM dispatches d JOIN messages m ON m.id = d.message_id
            WHERE m.user_id = $1 AND m.category <> 'transactional' AND d.channel = $2
              AND d.status <> 'skipped' AND d.queued_at > $3 AND m.id <> $4"#,
        f.user,
        ch,
        since,
        f.message_id
    )
    .fetch_one(&mut *conn)
    .await?;
    if today >= limits.non_transactional_per_person_per_day {
        return Ok(Err(format!(
            "daily cap: {} non-transactional messages a day",
            limits.non_transactional_per_person_per_day
        )));
    }
    Ok(Ok(()))
}

#[derive(Deserialize)]
struct ToSend {
    dispatch_id: Uuid,
}

/// Forgets the address of a message that went to one, and what it said, once its email is final.
async fn forget_address(conn: &mut PgConnection, dispatch: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE messages SET address = NULL, params = '{}'
          WHERE address IS NOT NULL AND id = (SELECT message_id FROM dispatches WHERE id = $1)",
        dispatch
    )
    .execute(conn)
    .await?;
    Ok(())
}

async fn finish(
    conn: &mut PgConnection,
    id: Uuid,
    status: &str,
    reason: Option<&str>,
    attempts: i32,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "UPDATE dispatches SET status = $2, reason = $3, attempts = $4, final_at = now(), content = NULL
          WHERE id = $1",
        id,
        status,
        reason,
        attempts
    )
    .execute(&mut *conn)
    .await?;
    forget_address(conn, id).await
}

/// `messaging.dispatch.send.<channel>` → `dispatch-send.<channel>`.
pub async fn dispatch_send(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let ToSend { dispatch_id } = msg.payload_as()?;
    let s = services(ctx)?;
    let Some(d) = sqlx::query!(
        "SELECT d.channel, d.status, d.content, m.id AS message_id, m.user_id, m.address, m.template, m.category
           FROM dispatches d JOIN messages m ON m.id = d.message_id
          WHERE d.id = $1 FOR UPDATE OF d",
        dispatch_id
    )
    .fetch_optional(ctx.tx())
    .await?
    else {
        return Ok(Outcome::Skip("no such dispatch (erased?)".into()));
    };
    if d.status != "queued" {
        return Ok(Outcome::Skip(format!("already {}", d.status)));
    }
    let attempts = msg.attempt;
    let channel = Channel::parse(&d.channel)
        .ok_or_else(|| HandlerError::fatal(format!("unknown channel {}", d.channel)))?;
    let Some(connector) = s.connectors.get(channel).cloned() else {
        finish(
            ctx.tx(),
            dispatch_id,
            "skipped",
            Some("channel off"),
            attempts,
        )
        .await?;
        return Ok(Outcome::done_with(json!({ "skipped": "channel off" })));
    };
    let content: Content = match d.content.map(serde_json::from_value) {
        Some(Ok(c)) => c,
        _ => {
            finish(
                ctx.tx(),
                dispatch_id,
                "failed",
                Some("no content"),
                attempts,
            )
            .await?;
            return Ok(Outcome::done_with(json!({ "failed": "no content" })));
        }
    };
    let Some(person) = recipient(&s, d.user_id, d.address.as_deref()).await? else {
        let why = "identity no longer knows this person";
        finish(ctx.tx(), dispatch_id, "failed", Some(why), attempts).await?;
        return Ok(Outcome::done_with(json!({ "failed": why })));
    };
    let address = address(channel, d.user_id, &person);
    // The address may have changed since planning.
    if suppressions::is_suppressed(&mut *ctx.tx(), channel.as_str(), &address.hash()).await? {
        let why = "the address is suppressed";
        finish(ctx.tx(), dispatch_id, "skipped", Some(why), attempts).await?;
        return Ok(Outcome::done_with(json!({ "skipped": why })));
    }
    let category = Category::parse(&d.category)
        .ok_or_else(|| HandlerError::fatal(format!("unknown category {}", d.category)))?;
    let app = d.template.split('.').next().unwrap_or_default();
    let sender = connectors::sender(&s.config, channel, app);
    let tags = [
        ("template", d.template.clone()),
        ("message", d.message_id.to_string()),
    ];
    let outcome = connector
        .send(Outgoing {
            dispatch_id,
            address: &address,
            content: &content,
            sender: &sender,
            category,
            tags: &tags,
        })
        .await;
    match outcome {
        Ok(sent) => {
            sqlx::query!(
                "UPDATE dispatches
                    SET status = 'sent', sent_at = now(), provider_id = $2, attempts = $3,
                        connector = $4, address_masked = $5, address_hash = $6,
                        content = CASE WHEN channel = 'device' THEN content END
                  WHERE id = $1",
                dispatch_id,
                sent.provider_id,
                attempts,
                connector.id(),
                address.masked(),
                address.hash(),
            )
            .execute(&mut *ctx.tx())
            .await?;
            forget_address(ctx.tx(), dispatch_id).await?;
            if let Some(message) = sent.publish {
                ctx.publish(message).await?;
            }
            if connector.keeps_outbox() {
                sqlx::query!(
                    "INSERT INTO dev_outbox (dispatch_id, channel, connector, address_masked, content)
                     VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
                    dispatch_id,
                    channel.as_str(),
                    connector.id(),
                    address.masked(),
                    serde_json::to_value(&content).map_err(HandlerError::fatal)?,
                )
                .execute(&mut *ctx.tx())
                .await?;
            }
            Ok(Outcome::done_with(json!({ "sent": sent.provider_id })))
        }
        Err(SendError::Permanent { reason, suppress }) => {
            finish(ctx.tx(), dispatch_id, "failed", Some(&reason), attempts).await?;
            if suppress {
                suppressions::suppress(
                    ctx.tx(),
                    Suppress {
                        channel: channel.as_str(),
                        hash: &address.hash(),
                        masked: &address.masked(),
                        reason: "rejected",
                        detail: Some(&reason),
                        provider_event: None,
                    },
                )
                .await?;
            }
            Ok(Outcome::done_with(json!({ "failed": reason })))
        }
        Err(SendError::Retry { reason, .. }) => {
            if u32::try_from(attempts).unwrap_or(u32::MAX) >= s.config.bus.max_attempts {
                let why = format!("gave up after {attempts} attempts: {reason}");
                finish(ctx.tx(), dispatch_id, "failed", Some(&why), attempts).await?;
                return Ok(Outcome::done_with(json!({ "failed": why })));
            }
            Err(HandlerError::retry(reason))
        }
    }
}
