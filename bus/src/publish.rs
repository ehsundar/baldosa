//! Publishing: the transactional outbox with fan-out at publish.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::{Error, Limits, Message, names};

/// What a publish did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Published {
    /// The message's id (the earlier one's when `duplicate`).
    pub id: Uuid,
    /// The dedup key was already used: nothing was written.
    pub duplicate: bool,
    /// Deliveries created: one per matching subscription.
    pub deliveries: u64,
}

/// Publishes one app's messages within the caller's transaction, enforcing `[limits.bus]`: only the
/// app's own topics (`<app>.…`, ADR-0034). Cheap to clone; keep one in the app's state
/// (`Bus::publisher`, or [`Publisher::new`] before the bus is built).
#[derive(Debug, Clone)]
pub struct Publisher {
    app: String,
    limits: Limits,
}

impl Publisher {
    pub fn new(app: &str, limits: Limits) -> Self {
        Self {
            app: app.to_owned(),
            limits,
        }
    }

    /// The app whose topics this publishes.
    pub fn app(&self) -> &str {
        &self.app
    }

    /// Writes `msg` and one delivery per subscription (active or paused, any app's) whose pattern
    /// matches its topic. Pass the caller's transaction (`&mut *tx`): the message exists if and only if
    /// it commits. A dedup key is the app's own: it is stored as `<app>:<key>`.
    pub async fn publish(
        &self,
        conn: &mut PgConnection,
        mut msg: Message,
    ) -> Result<Published, Error> {
        self.check(&msg)?;
        msg.dedup_key = msg.dedup_key.map(|k| format!("{}:{k}", self.app));
        let id = Uuid::now_v7();
        let correlation = msg.correlation_id.unwrap_or(id);
        let headers = serde_json::Value::Object(msg.headers);
        let delay_secs = msg.delay.map(|d| d.as_secs_f64());
        let inserted = sqlx::query_scalar!(
            r#"
            INSERT INTO bus.messages
                (id, topic, key, payload, headers, dedup_key, correlation_id, causation_id, available_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                    coalesce($9, now() + make_interval(secs => coalesce($10::float8, 0))))
            ON CONFLICT (dedup_key) DO NOTHING
            RETURNING available_at
            "#,
            id,
            msg.topic,
            msg.key,
            msg.payload,
            headers,
            msg.dedup_key,
            correlation,
            msg.causation_id,
            msg.at,
            delay_secs,
        )
        .fetch_optional(&mut *conn)
        .await?;
        let Some(available_at) = inserted else {
            let existing = sqlx::query_scalar!(
                "SELECT id FROM bus.messages WHERE dedup_key = $1",
                msg.dedup_key
            )
            .fetch_one(&mut *conn)
            .await?;
            return Ok(Published {
                id: existing,
                duplicate: true,
                deliveries: 0,
            });
        };
        if msg.supersede
            && let Some(key) = &msg.key
        {
            sqlx::query!(
                r#"
                UPDATE bus.deliveries d
                SET status = 'skipped', finished_at = now(),
                    result = jsonb_build_object('superseded_by', $1::uuid)
                FROM bus.messages m
                WHERE m.id = d.message_id AND m.topic = $2 AND d.key = $3 AND d.status = 'pending'
                "#,
                id,
                msg.topic,
                key,
            )
            .execute(&mut *conn)
            .await?;
        }
        let deliveries = sqlx::query!(
            r#"
            INSERT INTO bus.deliveries (message_id, subscription, key, next_attempt_at)
            SELECT $1, s.name, $2, $3
            FROM bus.subscriptions s
            WHERE s.status <> 'retired' AND bus.topic_matches(s.pattern, $4)
            ORDER BY s.name
            "#,
            id,
            msg.key,
            available_at,
            msg.topic,
        )
        .execute(&mut *conn)
        .await?
        .rows_affected();
        tracing::debug!(message_id = %id, topic = %msg.topic, deliveries, "published");
        Ok(Published {
            id,
            duplicate: false,
            deliveries,
        })
    }

    fn check(&self, msg: &Message) -> Result<(), Error> {
        let l = &self.limits;
        if !names::is_topic(&msg.topic) {
            return Err(Error::InvalidName(msg.topic.clone()));
        }
        if !names::owns(&self.app, &msg.topic) {
            return Err(Error::NotOwner {
                app: self.app.clone(),
                topic: msg.topic.clone(),
            });
        }
        too_large("topic", msg.topic.len(), l.name_bytes)?;
        for k in [&msg.key, &msg.dedup_key].into_iter().flatten() {
            too_large("key", k.len(), l.key_bytes)?;
        }
        too_large("payload", json_len(&msg.payload), l.payload_bytes)?;
        let headers: usize = msg.headers.iter().map(|(k, v)| k.len() + json_len(v)).sum();
        too_large("headers", headers, l.headers_bytes)
    }
}

fn json_len(v: &serde_json::Value) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

fn too_large(what: &'static str, size: usize, max: usize) -> Result<(), Error> {
    if size > max {
        return Err(Error::TooLarge { what, size, max });
    }
    Ok(())
}
