//! [`Message`]: what is published.

use std::time::Duration;

use serde_json::{Map, Value};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::Delivered;

/// The header of [`Message::private`].
pub(crate) const PRIVATE: &str = "private";

/// A message to publish: a topic and a JSON payload, plus optional ordering key, dedup key,
/// correlation and causation ids, headers and a delay.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub(crate) topic: String,
    pub(crate) payload: Value,
    pub(crate) key: Option<String>,
    pub(crate) dedup_key: Option<String>,
    pub(crate) correlation_id: Option<Uuid>,
    pub(crate) causation_id: Option<Uuid>,
    pub(crate) headers: Map<String, Value>,
    pub(crate) delay: Option<Duration>,
    pub(crate) at: Option<OffsetDateTime>,
    pub(crate) supersede: bool,
}

impl Message {
    pub fn new(topic: impl Into<String>, payload: Value) -> Self {
        Self {
            topic: topic.into(),
            payload,
            key: None,
            dedup_key: None,
            correlation_id: None,
            causation_id: None,
            headers: Map::new(),
            delay: None,
            at: None,
            supersede: false,
        }
    }

    /// Deliveries with the same key run in publish order, per subscription; a dead one blocks its key
    /// until it is replayed or skipped.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Latest wins: publishing this skips the deliveries of earlier messages with the same topic and
    /// key that have not started yet (status `pending`), so a burst of requests for the same thing
    /// (rebuild an index, write a manifest) runs once. Needs a [`Message::key`]; the skipped deliveries
    /// say which message superseded them.
    #[must_use]
    pub fn supersede(mut self) -> Self {
        self.supersede = true;
        self
    }

    /// A second publish with the same dedup key (within the retention) is a no-op.
    #[must_use]
    pub fn dedup(mut self, dedup_key: impl Into<String>) -> Self {
        self.dedup_key = Some(dedup_key.into());
        self
    }

    /// Ties a chain of messages together (an order, a rental); defaults to the message's own id, or the
    /// correlation id of the message it was caused by.
    #[must_use]
    pub fn correlation(mut self, id: Uuid) -> Self {
        self.correlation_id = Some(id);
        self
    }

    /// The message being handled when this one is published (done for you by [`crate::Ctx::publish`]).
    #[must_use]
    pub fn caused_by(mut self, incoming: &Delivered) -> Self {
        self.causation_id = Some(incoming.message_id);
        self.correlation_id.get_or_insert(incoming.correlation_id);
        self
    }

    /// Its payload holds something that no admin may read (a code that signs somebody in): the admin screens say so
    /// instead of showing it. It is stored and delivered like any other.
    #[must_use]
    pub fn private(self) -> Self {
        self.header(PRIVATE, true)
    }

    /// A free-form header (shown in the admin screens, never interpreted by the bus, but for [`Message::private`]).
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Delivered no sooner than `delay` after publishing.
    #[must_use]
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self.at = None;
        self
    }

    /// Delivered no sooner than `at`.
    #[must_use]
    pub fn at(mut self, at: OffsetDateTime) -> Self {
        self.at = Some(at);
        self.delay = None;
        self
    }

    pub fn topic(&self) -> &str {
        &self.topic
    }
}
