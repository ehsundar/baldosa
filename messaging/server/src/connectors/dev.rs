//! The `dev` connector: sends nothing. `dispatch-send` keeps the content in `dev_outbox` (the admin's
//! Outbox), so development and staging show exactly what would have gone out.

use uuid::Uuid;

use super::{BoxFuture, Connector, Outgoing, SendError, Sent};
use crate::templates::Channel;

pub struct Dev {
    id: String,
    channel: Channel,
}

impl Dev {
    pub fn new(id: &str, channel: Channel) -> Self {
        Self {
            id: id.to_owned(),
            channel,
        }
    }
}

impl Connector for Dev {
    fn id(&self) -> &str {
        &self.id
    }

    fn channel(&self) -> Channel {
        self.channel
    }

    fn keeps_outbox(&self) -> bool {
        true
    }

    fn send<'a>(&'a self, out: Outgoing<'a>) -> BoxFuture<'a, Result<Sent, SendError>> {
        let id: Uuid = out.dispatch_id;
        Box::pin(async move {
            Ok(Sent {
                provider_id: Some(format!("dev-{id}")),
                publish: None,
            })
        })
    }
}
