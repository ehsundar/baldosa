//! The `mosaic` connector: a notification for a person's mosaic devices. There is no provider to call:
//! it hands back a bus message, [`NOTIFY`], that `dispatch-send.device` publishes in the transaction that
//! marks the dispatch sent. mosaic (`mosaic.notifications`) takes it to the devices.

use serde_json::json;

use super::{Address, BoxFuture, Connector, Content, Outgoing, SendError, Sent};
use crate::templates::Channel;

/// Key: the user id. Payload: `{dispatch_id, user_id, notification: {app, route, title, text, sound}}`.
pub const NOTIFY: &str = "messaging.device.notify";

pub struct Mosaic {
    id: String,
}

impl Mosaic {
    pub fn new(id: &str) -> Self {
        Self { id: id.to_owned() }
    }
}

impl Connector for Mosaic {
    fn id(&self) -> &str {
        &self.id
    }

    fn channel(&self) -> Channel {
        Channel::Device
    }

    fn send<'a>(&'a self, out: Outgoing<'a>) -> BoxFuture<'a, Result<Sent, SendError>> {
        Box::pin(async move {
            let (Address::Devices(user), Content::Device(notification)) =
                (out.address, out.content)
            else {
                return Err(SendError::Permanent {
                    reason: "not a device notification".into(),
                    suppress: false,
                });
            };
            let message = bus::Message::new(
                NOTIFY,
                json!({
                    "dispatch_id": out.dispatch_id,
                    "user_id": user,
                    "notification": notification,
                }),
            )
            .key(user.to_string())
            .dedup(format!("device:{}", out.dispatch_id));
            Ok(Sent {
                provider_id: None,
                publish: Some(message),
            })
        })
    }
}
