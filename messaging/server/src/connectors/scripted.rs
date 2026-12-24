//! A test double: answers the outcomes it was given, in order (then `Ok`), and remembers every send.

use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard},
};

use uuid::Uuid;

use super::{Address, BoxFuture, Connector, Content, Outgoing, SendError, Sent};
use crate::templates::Channel;

/// One remembered send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub dispatch_id: Uuid,
    pub address: Address,
    pub content: Content,
}

pub struct Scripted {
    id: String,
    channel: Channel,
    outcomes: Mutex<VecDeque<Result<Sent, SendError>>>,
    calls: Mutex<Vec<Call>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Scripted {
    pub fn new(id: &str, channel: Channel) -> Self {
        Self {
            id: id.to_owned(),
            channel,
            outcomes: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
        }
    }

    /// Queues the answer to a later send.
    pub fn then(&self, outcome: Result<Sent, SendError>) {
        lock(&self.outcomes).push_back(outcome);
    }

    /// Every send so far.
    pub fn calls(&self) -> Vec<Call> {
        lock(&self.calls).clone()
    }
}

impl Connector for Scripted {
    fn id(&self) -> &str {
        &self.id
    }

    fn channel(&self) -> Channel {
        self.channel
    }

    fn send<'a>(&'a self, out: Outgoing<'a>) -> BoxFuture<'a, Result<Sent, SendError>> {
        lock(&self.calls).push(Call {
            dispatch_id: out.dispatch_id,
            address: out.address.clone(),
            content: out.content.clone(),
        });
        let outcome = lock(&self.outcomes).pop_front().unwrap_or_else(|| {
            Ok(Sent {
                provider_id: Some(format!("scripted-{}", out.dispatch_id)),
                publish: None,
            })
        });
        Box::pin(async move { outcome })
    }
}
