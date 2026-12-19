//! Campaigns (messaging/docs/messaging.md §9): an admin sends one template, with one set of parameters, to many
//! people. The admin's screens and actions are [`crate::admin::campaigns`]; this module is the fan-out.
//!
//! **Lifecycle.** `draft` → `scheduled` (a `messaging.campaign.started` message due at `scheduled_at`) → `running`
//! → `done`; `running` ⇄ `paused`; anything not finished → `cancelled`. Each (re)start bumps the
//! campaign's `generation`, so a page published before a pause or a reschedule finds itself stale and
//! does nothing.
//!
//! **Fan-out.** `messaging.campaign.page` (key = the campaign) reads one page of the audience after the campaign's
//! `cursor` (`limits.messaging.campaign_batch_size` ids: pasted ids from `campaign_recipients`, the rest
//! from identity's `GET /internal/users`), inserts one message per person (idempotency key
//! `campaign:<id>`, so a retried page requests nobody twice) and publishes `messaging.message.requested` for each,
//! paced at the template's channels' `bulk_per_second`; then it moves the cursor and publishes the next
//! page for when this one's messages are due. Each page is one transaction, so a crash resumes at the
//! last cursor. An empty or last page marks the campaign `done`.
//!
//! **Planning** is `message-plan`'s as for any message (consent filters the audience then), except that a
//! cancelled campaign's messages are skipped, campaign messages are sent by `dispatch-send.<channel>.bulk`
//! and an admin's test (`test`) is marked `[test]` and reaches the admin whatever their preferences.
//! Pausing stops at the next page: the messages of the page in flight still go out.
//!
//! | Subscription | Pattern | Handler |
//! |---|---|---|
//! | `campaign-start` | `messaging.campaign.started` | [`campaign_start`]: a scheduled campaign starts |
//! | `campaign-page` | `messaging.campaign.page` | [`campaign_page`]: one page of the audience |

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{
    config::Config,
    identity::PeopleFilter,
    jobs::services,
    requests::MESSAGE_REQUESTED,
    templates::{Category, ParamType, Template},
};

pub const CAMPAIGN_STARTED: &str = "messaging.campaign.started";
pub const CAMPAIGN_PAGE: &str = "messaging.campaign.page";

/// Who a campaign goes to (`campaigns.audience`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Audience {
    /// User ids pasted by the admin (`campaign_recipients`).
    Ids,
    /// Everyone with a role in identity.
    Role { role: String },
    /// Everyone identity lists as active.
    Everyone,
    /// People an import created who never signed in (for invitations).
    Imported,
}

impl Audience {
    /// For the admin.
    pub fn describe(&self) -> String {
        match self {
            Self::Ids => "Pasted user ids".into(),
            Self::Role { role } => format!("Everyone with the role {role}"),
            Self::Everyone => "Everyone".into(),
            Self::Imported => "Imported people who never signed in".into(),
        }
    }

    /// Identity's filter for this audience and template; `None` for pasted ids. People who never signed
    /// in are left out unless the template reaches them, so they are not requested only to be skipped.
    pub fn filter(&self, t: &Template) -> Option<PeopleFilter> {
        let signed_in = (!t.reach_never_signed_in).then_some(true);
        match self {
            Self::Ids => None,
            Self::Role { role } => Some(PeopleFilter {
                role: Some(role.clone()),
                signed_in,
                origin: None,
            }),
            Self::Everyone => Some(PeopleFilter {
                signed_in,
                ..PeopleFilter::default()
            }),
            Self::Imported => Some(PeopleFilter {
                role: None,
                signed_in: Some(false),
                origin: Some("imported".into()),
            }),
        }
    }
}

/// `[a-z0-9._-]`, 1 to 100 characters: a role name as identity's configuration writes it.
pub fn is_role(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// Whether an admin may send `t` as a campaign: messaging sends it, and it is not transactional.
pub fn sendable(t: &Template) -> bool {
    t.sent_by(crate::auth::APP) && t.category != Category::Transactional
}

/// The idempotency key of a campaign's messages.
pub fn message_key(campaign: Uuid) -> String {
    format!("campaign:{campaign}")
}

/// Messages a second for `t`'s campaign messages: the slowest `bulk_per_second` of its external
/// channels; `None` (no pacing) when it uses the inbox only.
pub fn pace(config: &Config, t: &Template) -> Option<u32> {
    t.external
        .iter()
        .filter_map(|c| config.channels.get(c.as_str()).map(|c| c.bulk_per_second))
        .min()
}

/// When the `i`-th message of a page starting at `base` is due.
pub fn due(base: OffsetDateTime, i: usize, per_second: Option<u32>) -> OffsetDateTime {
    match per_second {
        Some(ps) if ps > 0 => {
            let millis = i64::try_from(i).unwrap_or(i64::MAX).saturating_mul(1000) / i64::from(ps);
            base + Duration::milliseconds(millis)
        }
        _ => base,
    }
}

/// What a campaign's messages are created from.
pub struct Request<'a> {
    pub campaign: Uuid,
    pub template: &'a Template,
    pub params: &'a Value,
    pub test: bool,
}

/// The inviter of an invitation: the template's first `user` parameter (as in requests).
fn inviter(t: &Template, params: &Value) -> Option<String> {
    t.params
        .iter()
        .find(|p| p.kind == ParamType::User)
        .and_then(|p| params.get(&p.name))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Inserts one message per user (the `i`-th due at `due(base, i, per_second)`) and publishes
/// `messaging.message.requested` for each new one; how many were new. A test gets a key of its own each time.
pub async fn request(
    conn: &mut PgConnection,
    publisher: &bus::Publisher,
    r: &Request<'_>,
    users: &[Uuid],
    base: OffsetDateTime,
    per_second: Option<u32>,
) -> Result<usize, bus::Error> {
    let key = if r.test {
        format!("{}:test:{}", message_key(r.campaign), Uuid::now_v7())
    } else {
        message_key(r.campaign)
    };
    let ids: Vec<Uuid> = users.iter().map(|_| Uuid::now_v7()).collect();
    let at: Vec<OffsetDateTime> = (0..users.len()).map(|i| due(base, i, per_second)).collect();
    let rows = sqlx::query!(
        r#"INSERT INTO messages (id, template, user_id, app, idempotency_key, params, category,
                                 inviter, campaign_id, test, send_at)
           SELECT u.id, $3, u.user_id, $4, $5, $6, $7, $8, $9, $10, u.at
             FROM unnest($1::uuid[], $2::uuid[], $11::timestamptz[]) AS u (id, user_id, at)
           ON CONFLICT (app, idempotency_key, user_id) DO NOTHING
           RETURNING id, user_id, send_at AS "send_at!""#,
        &ids,
        users,
        r.template.id,
        crate::auth::APP,
        key,
        r.params,
        r.template.category.as_str(),
        inviter(r.template, r.params),
        r.campaign,
        r.test,
        &at,
    )
    .fetch_all(&mut *conn)
    .await?;
    for m in &rows {
        publisher
            .publish(
                &mut *conn,
                bus::Message::new(MESSAGE_REQUESTED, json!({ "message_id": m.id }))
                    .key(m.user_id.to_string())
                    .dedup(format!("requested:{}", m.id))
                    .correlation(r.campaign)
                    .at(m.send_at),
            )
            .await?;
    }
    Ok(rows.len())
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Step {
    pub campaign_id: Uuid,
    pub generation: i32,
}

/// `messaging.campaign.page` for generation `generation`, due `at`; `tag` tells pages of one generation apart.
pub fn page_message(
    campaign: Uuid,
    generation: i32,
    tag: &str,
    at: Option<OffsetDateTime>,
) -> bus::Message {
    let m = bus::Message::new(
        CAMPAIGN_PAGE,
        json!({ "campaign_id": campaign, "generation": generation }),
    )
    .key(campaign.to_string())
    .dedup(format!("campaign-page:{campaign}:{generation}:{tag}"))
    .correlation(campaign);
    // None: due now by the database's clock, the one the bus compares with (not this process's).
    match at {
        Some(at) => m.at(at),
        None => m,
    }
}

/// `messaging.campaign.started` for a schedule, due `at`.
pub fn start_message(campaign: Uuid, generation: i32, at: OffsetDateTime) -> bus::Message {
    bus::Message::new(
        CAMPAIGN_STARTED,
        json!({ "campaign_id": campaign, "generation": generation }),
    )
    .key(campaign.to_string())
    .dedup(format!("campaign-start:{campaign}:{generation}"))
    .correlation(campaign)
    .at(at)
}

/// `messaging.campaign.started` → `campaign-start`: a scheduled campaign becomes `running` and its first page
/// is published.
pub async fn campaign_start(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let Step {
        campaign_id,
        generation,
    } = msg.payload_as()?;
    let started = sqlx::query_scalar!(
        "UPDATE campaigns SET status = 'running', started_at = coalesce(started_at, now())
          WHERE id = $1 AND status = 'scheduled' AND generation = $2
          RETURNING id",
        campaign_id,
        generation
    )
    .fetch_optional(ctx.tx())
    .await?;
    if started.is_none() {
        return Ok(Outcome::Skip(
            "not scheduled any more (started, rescheduled or cancelled)".into(),
        ));
    }
    ctx.publish(page_message(campaign_id, generation, "start", None))
        .await?;
    Ok(Outcome::done_with(json!({ "started": campaign_id })))
}

/// `messaging.campaign.page` → `campaign-page` (see the module docs).
pub async fn campaign_page(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let Step {
        campaign_id,
        generation,
    } = msg.payload_as()?;
    let s = services(ctx)?;
    let Some(c) = sqlx::query!(
        "SELECT template, params, audience, status, generation, cursor
           FROM campaigns WHERE id = $1 FOR UPDATE",
        campaign_id
    )
    .fetch_optional(ctx.tx())
    .await?
    else {
        return Ok(Outcome::Skip("no such campaign".into()));
    };
    if c.status != "running" || c.generation != generation {
        return Ok(Outcome::Skip(format!(
            "the campaign is {} (generation {})",
            c.status, c.generation
        )));
    }
    let Some(t) = s.templates.get(&c.template) else {
        sqlx::query!(
            "UPDATE campaigns SET status = 'cancelled', finished_at = now() WHERE id = $1",
            campaign_id
        )
        .execute(ctx.tx())
        .await?;
        return Ok(Outcome::done_with(
            json!({ "cancelled": "the template no longer exists" }),
        ));
    };
    let audience: Audience = serde_json::from_value(c.audience).map_err(HandlerError::fatal)?;
    let size = s.config.limits.messaging.campaign_batch_size;
    let (ids, last_page) = match audience.filter(t) {
        None => {
            let ids = sqlx::query_scalar!(
                "SELECT user_id FROM campaign_recipients
                  WHERE campaign_id = $1 AND ($2::uuid IS NULL OR user_id > $2)
                  ORDER BY user_id LIMIT $3",
                campaign_id,
                c.cursor,
                size
            )
            .fetch_all(ctx.tx())
            .await?;
            let last = i64::try_from(ids.len()).unwrap_or(i64::MAX) < size;
            (ids, last)
        }
        Some(filter) => {
            let page = s
                .identity
                .people(&filter, c.cursor, size)
                .await
                .map_err(HandlerError::retry)?;
            let last = page.next.is_none();
            (page.ids, last)
        }
    };
    let per_second = pace(&s.config, t);
    // The database's clock: the bus decides what is due by it, and this process's may differ (a container).
    let base = sqlx::query_scalar!(r#"SELECT now() AS "now!""#)
        .fetch_one(ctx.tx())
        .await?;
    let requested = request(
        ctx.tx(),
        &s.publisher,
        &Request {
            campaign: campaign_id,
            template: t,
            params: &c.params,
            test: false,
        },
        &ids,
        base,
        per_second,
    )
    .await?;
    let n = i32::try_from(requested).unwrap_or(i32::MAX);
    let cursor = ids.last().copied().or(c.cursor);
    if last_page {
        sqlx::query!(
            "UPDATE campaigns SET status = 'done', finished_at = now(), cursor = $2,
                    requested = requested + $3
              WHERE id = $1",
            campaign_id,
            cursor,
            n
        )
        .execute(ctx.tx())
        .await?;
    } else {
        sqlx::query!(
            "UPDATE campaigns SET cursor = $2, requested = requested + $3 WHERE id = $1",
            campaign_id,
            cursor,
            n
        )
        .execute(ctx.tx())
        .await?;
        let next = due(base, ids.len(), per_second);
        let tag = cursor.map_or_else(|| "start".to_owned(), |u| u.to_string());
        ctx.publish(page_message(campaign_id, generation, &tag, Some(next)))
            .await?;
    }
    Ok(Outcome::done_with(json!({
        "page": ids.len(),
        "requested": requested,
        "done": last_page,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_paced() {
        let base = OffsetDateTime::UNIX_EPOCH;
        assert_eq!(due(base, 0, Some(2)), base);
        assert_eq!(due(base, 3, Some(2)), base + Duration::milliseconds(1500));
        assert_eq!(due(base, 500, Some(1)), base + Duration::seconds(500));
        assert_eq!(due(base, 500, None), base);
    }

    #[test]
    fn audiences_round_trip_and_roles_are_checked() {
        let a = Audience::Role {
            role: "member".into(),
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v, json!({ "kind": "role", "role": "member" }));
        assert_eq!(serde_json::from_value::<Audience>(v).unwrap(), a);
        assert!(is_role("messaging.admin"));
        assert!(!is_role("x&signed_in=false"));
        assert!(!is_role(""));
    }
}
