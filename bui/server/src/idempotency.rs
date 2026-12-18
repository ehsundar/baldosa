//! Running a BUI action at most once per `(user, action, Idempotency-Key)` (bui/docs/server-driven-ui.md
//! §4.3, ADR-0013): a retry with the same key and body replays the stored result, the same key with
//! another body is an `idempotency_key_reused` error, a retry while the first request still runs is
//! `request_in_progress`, and a transport failure releases the key so the client's retry runs again.
//!
//! The app stores records with its own SQL by implementing [`Store`]; every claim carries a fresh id,
//! and [`Store::store`] / [`Store::release`] only touch the record while it still holds that claim.

use std::future::Future;

use bui::{ActionResult, Params};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// What a request finds when it tries to claim its key.
#[derive(Debug, Clone, PartialEq)]
pub enum Claim {
    /// The key is ours under this claim id.
    Claimed(Uuid),
    /// The same request already finished: replay this result.
    Done(serde_json::Value),
    /// The same request is still running.
    InProgress,
    /// The key was used for a different request.
    Conflict,
}

/// Idempotency records, in the app's database.
pub trait Store {
    type Error;

    /// Claims the key for this request (`hash` is [`request_hash`]); expired records and abandoned
    /// claims are taken over.
    fn claim(
        &self,
        user: Uuid,
        action: &str,
        key: &str,
        hash: &[u8],
    ) -> impl Future<Output = Result<Claim, Self::Error>> + Send;

    /// Stores the result of a claimed request; `false` when the claim was taken over meanwhile.
    fn store(
        &self,
        user: Uuid,
        action: &str,
        key: &str,
        claim: Uuid,
        result: &serde_json::Value,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    /// Releases a claim whose request failed; `false` when it was taken over meanwhile.
    fn release(
        &self,
        user: Uuid,
        action: &str,
        key: &str,
        claim: Uuid,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

/// SHA-256 of the action id and the canonical body (`Params` is ordered, so equal bodies hash equally).
pub fn request_hash(action: &str, params: &Params) -> Vec<u8> {
    // A map of strings to plain values always serialises.
    let body = serde_json::to_vec(params).unwrap_or_default();
    let mut h = Sha256::new();
    h.update(action.as_bytes());
    h.update([0]);
    h.update(&body);
    h.finalize().to_vec()
}

pub fn in_progress() -> ActionResult {
    ActionResult::error(
        "request_in_progress",
        "This is still being processed. Try again in a moment.",
    )
}

pub fn key_reused() -> ActionResult {
    ActionResult::error(
        "idempotency_key_reused",
        "This request was already sent with different values. Please try again.",
    )
}

/// Runs `run(params)` at most once for `(user, action, key)`. A stored result that no longer decodes is
/// an error of the app's type, through `From<serde_json::Error>`.
pub async fn run_once<S, E, F, Fut>(
    store: &S,
    user: Uuid,
    action: &str,
    key: &str,
    params: Params,
    run: F,
) -> Result<ActionResult, E>
where
    S: Store,
    E: From<S::Error> + From<serde_json::Error>,
    F: FnOnce(Params) -> Fut,
    Fut: Future<Output = Result<ActionResult, E>>,
{
    let hash = request_hash(action, &params);
    let claim = match store.claim(user, action, key, &hash).await? {
        Claim::Claimed(id) => id,
        Claim::Done(stored) => return Ok(serde_json::from_value(stored)?),
        Claim::InProgress => return Ok(in_progress()),
        Claim::Conflict => return Ok(key_reused()),
    };
    match run(params).await {
        Ok(result) => {
            let stored = serde_json::to_value(&result)?;
            if !store.store(user, action, key, claim, &stored).await? {
                // Ran past the claim window and a retry took the key over: its result wins.
                tracing::warn!(
                    action,
                    "idempotency claim was taken over; result not stored"
                );
            }
            Ok(result)
        }
        Err(err) => {
            match store.release(user, action, key, claim).await {
                Ok(true) => {}
                Ok(false) => tracing::debug!(action, "idempotency claim already taken over"),
                Err(_) => tracing::warn!(action, "cannot release an idempotency key"),
            }
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Mutex};

    use bui::{FormValue, Tone};

    use super::*;

    #[derive(Debug)]
    enum Error {
        Store,
        Json,
        Action,
    }

    impl From<serde_json::Error> for Error {
        fn from(_: serde_json::Error) -> Self {
            Self::Json
        }
    }

    type Record = (Vec<u8>, Uuid, Option<serde_json::Value>);

    /// An in-memory store with the same rules as the SQL ones (no expiry).
    #[derive(Default)]
    struct Memory(Mutex<HashMap<(Uuid, String, String), Record>>);

    impl Store for Memory {
        type Error = Error;

        async fn claim(
            &self,
            user: Uuid,
            action: &str,
            key: &str,
            hash: &[u8],
        ) -> Result<Claim, Error> {
            let mut m = self.0.lock().map_err(|_| Error::Store)?;
            let k = (user, action.to_owned(), key.to_owned());
            Ok(match m.get(&k) {
                None => {
                    let id = Uuid::now_v7();
                    m.insert(k, (hash.to_vec(), id, None));
                    Claim::Claimed(id)
                }
                Some((h, ..)) if h != hash => Claim::Conflict,
                Some((_, _, Some(r))) => Claim::Done(r.clone()),
                Some((_, _, None)) => Claim::InProgress,
            })
        }

        async fn store(
            &self,
            user: Uuid,
            action: &str,
            key: &str,
            claim: Uuid,
            result: &serde_json::Value,
        ) -> Result<bool, Error> {
            let mut m = self.0.lock().map_err(|_| Error::Store)?;
            Ok(
                match m.get_mut(&(user, action.to_owned(), key.to_owned())) {
                    Some(r) if r.1 == claim => {
                        r.2 = Some(result.clone());
                        true
                    }
                    _ => false,
                },
            )
        }

        async fn release(
            &self,
            user: Uuid,
            action: &str,
            key: &str,
            claim: Uuid,
        ) -> Result<bool, Error> {
            let mut m = self.0.lock().map_err(|_| Error::Store)?;
            let k = (user, action.to_owned(), key.to_owned());
            if m.get(&k).is_some_and(|r| r.1 == claim && r.2.is_none()) {
                m.remove(&k);
                return Ok(true);
            }
            Ok(false)
        }
    }

    fn params(v: &str) -> Params {
        Params::from([("text".to_owned(), FormValue::Text(v.to_owned()))])
    }

    #[tokio::test]
    async fn runs_once_replays_and_refuses_another_body() {
        let store = Memory::default();
        let user = Uuid::now_v7();
        let runs = Mutex::new(0);
        let act = |_: Params| async {
            *runs.lock().unwrap() += 1;
            Ok::<_, Error>(ActionResult::ok().toast("Added", Tone::Neutral))
        };
        let a = run_once(&store, user, "x.add", "k", params("a"), act)
            .await
            .unwrap();
        let b = run_once(&store, user, "x.add", "k", params("a"), act)
            .await
            .unwrap();
        assert_eq!(a, b);
        assert_eq!(*runs.lock().unwrap(), 1);
        let c = run_once(&store, user, "x.add", "k", params("other"), act)
            .await
            .unwrap();
        assert_eq!(c, key_reused());
    }

    #[tokio::test]
    async fn a_failed_run_releases_the_key() {
        let store = Memory::default();
        let user = Uuid::now_v7();
        let failed = run_once(&store, user, "x.add", "k", params("a"), |_| async {
            Err::<ActionResult, _>(Error::Action)
        })
        .await;
        assert!(matches!(failed, Err(Error::Action)));
        let retried = run_once(&store, user, "x.add", "k", params("a"), |_| async {
            Ok::<_, Error>(ActionResult::ok())
        })
        .await
        .unwrap();
        assert_eq!(retried, ActionResult::ok());
    }

    #[tokio::test]
    async fn a_running_request_is_in_progress() {
        let store = Memory::default();
        let user = Uuid::now_v7();
        let hash = request_hash("x.add", &params("a"));
        assert!(matches!(
            store.claim(user, "x.add", "k", &hash).await.unwrap(),
            Claim::Claimed(_)
        ));
        let r = run_once(&store, user, "x.add", "k", params("a"), |_| async {
            Ok::<_, Error>(ActionResult::ok())
        })
        .await
        .unwrap();
        assert_eq!(r, in_progress());
    }
}
