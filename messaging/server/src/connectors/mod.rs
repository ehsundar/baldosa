//! Connectors (messaging/docs/messaging.md §5): what sends one dispatch on one external channel. A connector
//! never touches the database: `dispatch-send.<channel>` ([`crate::plan`]) hands it an [`Outgoing`] and
//! records the outcome. Configuration picks the connector per channel (`[channels.*] connector`); the
//! code never names a provider outside this module.
//!
//! - [`dev`]: keeps what would be sent (`dev_outbox`, the admin's Outbox).
//! - [`mosaic`]: a notification on the person's mosaic devices, as a bus message mosaic takes.
//! - [`resend`]: email through Resend's API; its webhooks are read by [`resend::verify`].
//! - [`scripted`]: a test double that answers scripted outcomes and remembers what it was given.

pub mod dev;
pub mod mosaic;
pub mod resend;
pub mod scripted;

use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    config::{Config, ConnectorConfig},
    render::{Email, device::Notification},
    templates::{Category, Channel},
};

/// A boxed future (no `async-trait`): connectors are `Arc<dyn Connector>` chosen at start-up.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Where a dispatch goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Address {
    Email(String),
    /// Every mosaic device of this person: mosaic knows which they are.
    Devices(Uuid),
}

impl Address {
    /// For support screens: `a•••@gmail.com`.
    pub fn masked(&self) -> String {
        match self {
            Self::Email(e) => mask_email(e),
            Self::Devices(_) => "mosaic devices".to_owned(),
        }
    }

    /// SHA-256 of the normalised address (suppressions, support), never the address itself.
    pub fn hash(&self) -> Vec<u8> {
        match self {
            Self::Email(e) => Sha256::digest(e.trim().to_lowercase().as_bytes()).to_vec(),
            Self::Devices(user) => Sha256::digest(format!("devices:{user}").as_bytes()).to_vec(),
        }
    }
}

fn mask_email(e: &str) -> String {
    match e.trim().rsplit_once('@') {
        Some((local, domain)) => {
            let first: String = local.chars().take(1).collect();
            format!("{first}•••@{domain}")
        }
        None => "•••".to_owned(),
    }
}

/// What a dispatch sends, rendered at plan time (stored on the dispatch until it is final).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "channel", rename_all = "snake_case")]
pub enum Content {
    Email(Email),
    Device(Notification),
}

impl Content {
    pub fn channel(&self) -> Channel {
        match self {
            Self::Email(_) => Channel::Email,
            Self::Device(_) => Channel::Device,
        }
    }
}

/// The sender's headers for email (`[channels.email] from`, `reply_to`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sender {
    pub from: String,
    pub reply_to: Option<String>,
}

/// One send.
#[derive(Debug, Clone, Copy)]
pub struct Outgoing<'a> {
    /// Also the idempotency key given to the provider.
    pub dispatch_id: Uuid,
    pub address: &'a Address,
    pub content: &'a Content,
    pub sender: &'a Sender,
    /// Providers with separate streams (transactional / broadcast).
    pub category: Category,
    /// Echoed back by providers' webhooks: template id, message id.
    pub tags: &'a [(&'static str, String)],
}

/// Accepted by the provider.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sent {
    /// Matches the provider's webhooks to the dispatch.
    pub provider_id: Option<String>,
    /// Published in the transaction that marks the dispatch sent (a connector never has the database):
    /// how a channel that another app serves goes out.
    pub publish: Option<bus::Message>,
}

/// Not sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// 429, 5xx, timeouts: the bus retries (until its attempts run out, then the dispatch fails).
    #[error("{reason}")]
    Retry {
        reason: String,
        after: Option<Duration>,
    },
    /// An invalid address, a rejection: the dispatch fails (and, later, the address is suppressed).
    #[error("{reason}")]
    Permanent { reason: String, suppress: bool },
}

pub trait Connector: Send + Sync + 'static {
    /// Its name in `[connectors]` (`dev`).
    fn id(&self) -> &str;
    fn channel(&self) -> Channel;
    /// Whether what it sends is kept in `dev_outbox` (the `dev` connector).
    fn keeps_outbox(&self) -> bool {
        false
    }
    fn send<'a>(&'a self, out: Outgoing<'a>) -> BoxFuture<'a, Result<Sent, SendError>>;
}

/// What a provider's webhook says happened to a send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Delivered,
    /// `hard`: the address does not work (suppressed); otherwise only recorded.
    Bounced {
        hard: bool,
    },
    Complained,
    /// The provider gave up after accepting it (quota, for example).
    Failed,
    /// The provider's own suppression list held it back.
    Suppressed,
    Opened,
    Clicked,
    /// Anything else (other kinds of event): recorded only.
    Other,
}

impl EventKind {
    /// Opened and clicked events are kept only when the channel has `track = true`.
    pub fn tracking(self) -> bool {
        matches!(self, Self::Opened | Self::Clicked)
    }
}

/// One verified provider event.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderEvent {
    /// The provider's event id (deduplication).
    pub id: String,
    /// The provider's name for it (`email.delivered`).
    pub provider_kind: String,
    /// The send's id at the provider ([`Sent::provider_id`]).
    pub provider_id: Option<String>,
    pub kind: EventKind,
    /// A bounce's type and message, a failure's reason.
    pub detail: Option<String>,
    pub payload: serde_json::Value,
}

/// The connector serving each channel that is on.
#[derive(Clone, Default)]
pub struct Connectors {
    by_channel: BTreeMap<Channel, Arc<dyn Connector>>,
}

impl std::fmt::Debug for Connectors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.by_channel.iter().map(|(c, k)| (c.as_str(), k.id())))
            .finish()
    }
}

impl Connectors {
    /// The connectors `[channels.*]` name (channels that are off have none).
    pub fn from_config(config: &Config) -> Self {
        let mut out = Self::default();
        for name in config.channels.keys() {
            let (Some(channel), Some((_, connector))) =
                (Channel::parse(name), config.channel(name))
            else {
                continue;
            };
            let c: Arc<dyn Connector> = match config.connectors.get(connector) {
                Some(ConnectorConfig::Dev) => Arc::new(dev::Dev::new(connector, channel)),
                Some(ConnectorConfig::Resend(r)) if channel == Channel::Email => {
                    let timeout =
                        Duration::from_secs(config.limits.messaging.connector_timeout_secs);
                    match resend::Resend::new(connector, r, timeout) {
                        Ok(c) => Arc::new(c),
                        Err(e) => {
                            tracing::error!(connector, error = %e, "could not build the connector; the channel is off");
                            continue;
                        }
                    }
                }
                Some(ConnectorConfig::Mosaic) if channel == Channel::Device => {
                    Arc::new(mosaic::Mosaic::new(connector))
                }
                Some(ConnectorConfig::Resend(_) | ConnectorConfig::Mosaic) | None => continue,
            };
            out.by_channel.insert(channel, c);
        }
        out
    }

    /// Serves `connector`'s channel with it (tests).
    #[must_use]
    pub fn with(mut self, connector: Arc<dyn Connector>) -> Self {
        self.by_channel.insert(connector.channel(), connector);
        self
    }

    /// Switches a channel off (tests).
    #[must_use]
    pub fn without(mut self, channel: Channel) -> Self {
        self.by_channel.remove(&channel);
        self
    }

    pub fn get(&self, channel: Channel) -> Option<&Arc<dyn Connector>> {
        self.by_channel.get(&channel)
    }
}

/// The sender of `app`'s messages on `channel` (`[channels.*] senders`, else `from`).
pub fn sender(config: &Config, channel: Channel, app: &str) -> Sender {
    let reply_to = config
        .channels
        .get(channel.as_str())
        .map(|c| c.reply_to.clone())
        .filter(|r| !r.is_empty());
    Sender {
        from: config
            .sender_for(channel.as_str(), app)
            .unwrap_or_default()
            .to_owned(),
        reply_to,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_masked_and_hashed_normalised() {
        let a = Address::Email("Ana.Lopez@Example.com ".into());
        assert_eq!(a.masked(), "A•••@Example.com");
        assert_eq!(
            a.hash(),
            Address::Email("ana.lopez@example.com".into()).hash()
        );
        assert_eq!(Address::Email("nope".into()).masked(), "•••");
        assert_eq!(Address::Devices(Uuid::nil()).masked(), "mosaic devices");
    }

    #[test]
    fn the_configuration_picks_the_connectors() {
        let c = Connectors::from_config(&Config::defaults().unwrap());
        assert_eq!(c.get(Channel::Email).unwrap().id(), "dev");
        assert_eq!(c.get(Channel::Device).unwrap().id(), "mosaic");
        let off = Config::with_overrides("[channels.email]\nconnector = \"\"\n").unwrap();
        assert!(Connectors::from_config(&off).get(Channel::Email).is_none());
        let prod = Config::with_overrides("environment = \"production\"\n").unwrap();
        assert!(
            Connectors::from_config(&prod).get(Channel::Email).is_none(),
            "dev is refused in production"
        );
        assert!(
            Connectors::from_config(&prod)
                .get(Channel::Device)
                .is_some(),
            "devices need no provider"
        );
        let resend = Config::with_overrides(
            "[channels.email]\nconnector = \"resend\"\n[connectors.resend]\napi_key = \"re_test\"\nwebhook_secret = \"whsec_dGVzdA==\"\n",
        )
        .unwrap();
        assert_eq!(
            Connectors::from_config(&resend)
                .get(Channel::Email)
                .unwrap()
                .id(),
            "resend"
        );
        let no_key = Config::with_overrides("[channels.email]\nconnector = \"resend\"\n").unwrap();
        assert!(
            Connectors::from_config(&no_key)
                .get(Channel::Email)
                .is_none(),
            "no key: off"
        );
    }

    #[test]
    fn each_app_has_its_sender() {
        let c = Config::defaults().unwrap();
        assert_eq!(
            sender(&c, Channel::Email, "tiles").from,
            "Baldosa <baldosa@ehsandar.dev>"
        );
        assert_eq!(
            sender(&c, Channel::Email, "nobody").from,
            "ehsandar.dev <hello@ehsandar.dev>"
        );
        assert_eq!(sender(&c, Channel::Email, "tiles").reply_to, None);
    }
}
