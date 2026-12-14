//! Idempotency claims against Postgres (`repo::idempotency`, migrations 0009 and 0012, ADR-0013):
//! in-progress claims, takeover of abandoned claims, replays, races, and fencing of stale claimers.
#![allow(clippy::unwrap_used)]

mod common;

use baldosa_api::{
    db::MIGRATOR,
    repo::idempotency::{self, Claim},
};
use futures::future::join_all;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

const ACTION: &str = "listing.report";
const KEY: &str = "key-1";
const TTL: i64 = 86_400;
const CLAIM: i64 = 60;

fn hash(n: u8) -> Vec<u8> {
    vec![n; 32]
}

async fn claim(pool: &PgPool, user: Uuid, h: &[u8]) -> Claim {
    idempotency::claim(pool, user, ACTION, KEY, h, TTL, CLAIM)
        .await
        .unwrap()
}

fn claimed(c: Claim) -> Uuid {
    match c {
        Claim::Claimed(id) => id,
        other => panic!("expected a claim, got {other:?}"),
    }
}

/// Makes the record look `secs` older, as if its request had stalled that long.
async fn back_date(pool: &PgPool, user: Uuid, secs: i64) {
    sqlx::query!(
        "UPDATE action_idempotency SET created_at = created_at - make_interval(secs => $2::bigint)
         WHERE user_id = $1",
        user,
        secs
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn stored(pool: &PgPool, user: Uuid) -> Option<(Uuid, Option<serde_json::Value>)> {
    sqlx::query!(
        "SELECT claim_id, result FROM action_idempotency WHERE user_id = $1",
        user
    )
    .fetch_optional(pool)
    .await
    .unwrap()
    .map(|r| (r.claim_id, r.result))
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_second_claim_waits_for_the_first(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let user = common::user(&pool, "Ana").await;
    claimed(claim(&pool, user, &hash(1)).await);
    assert_eq!(claim(&pool, user, &hash(1)).await, Claim::InProgress);
    assert_eq!(
        claim(&pool, user, &hash(2)).await,
        Claim::Conflict,
        "another body"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn stored_results_are_replayed(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let user = common::user(&pool, "Ana").await;
    let id = claimed(claim(&pool, user, &hash(1)).await);
    let result = json!({ "status": "ok" });
    assert!(
        idempotency::store(&pool, user, ACTION, KEY, id, &result)
            .await
            .unwrap()
    );
    assert_eq!(claim(&pool, user, &hash(1)).await, Claim::Done(result));
    assert_eq!(claim(&pool, user, &hash(2)).await, Claim::Conflict);
    // A finished record is not taken over after `claim_secs`, only after the TTL.
    back_date(&pool, user, CLAIM + 1).await;
    assert!(matches!(claim(&pool, user, &hash(1)).await, Claim::Done(_)));
    back_date(&pool, user, TTL).await;
    claimed(claim(&pool, user, &hash(2)).await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn abandoned_claims_are_taken_over(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let user = common::user(&pool, "Ana").await;
    let first = claimed(claim(&pool, user, &hash(1)).await);
    back_date(&pool, user, CLAIM - 5).await;
    assert_eq!(
        claim(&pool, user, &hash(1)).await,
        Claim::InProgress,
        "not yet"
    );
    back_date(&pool, user, 10).await;
    let second = claimed(claim(&pool, user, &hash(1)).await);
    assert_ne!(first, second, "the takeover gets a fresh claim id");
    assert_eq!(stored(&pool, user).await, Some((second, None)));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_stale_claimer_cannot_store_or_release(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let user = common::user(&pool, "Ana").await;
    let stale = claimed(claim(&pool, user, &hash(1)).await);
    back_date(&pool, user, CLAIM + 1).await;
    let fresh = claimed(claim(&pool, user, &hash(1)).await);

    // The first request finally fails: its release must not free the new claim…
    assert!(
        !idempotency::release(&pool, user, ACTION, KEY, stale)
            .await
            .unwrap()
    );
    assert_eq!(stored(&pool, user).await, Some((fresh, None)));
    // …nor may its late result overwrite the new claim's.
    assert!(
        !idempotency::store(&pool, user, ACTION, KEY, stale, &json!({ "who": "stale" }))
            .await
            .unwrap()
    );
    assert_eq!(stored(&pool, user).await, Some((fresh, None)));
    assert_eq!(claim(&pool, user, &hash(1)).await, Claim::InProgress);

    let result = json!({ "who": "fresh" });
    assert!(
        idempotency::store(&pool, user, ACTION, KEY, fresh, &result)
            .await
            .unwrap()
    );
    assert!(
        !idempotency::store(&pool, user, ACTION, KEY, stale, &json!({ "who": "stale" }))
            .await
            .unwrap()
    );
    assert_eq!(claim(&pool, user, &hash(1)).await, Claim::Done(result));
    // Releasing a finished claim does nothing either.
    assert!(
        !idempotency::release(&pool, user, ACTION, KEY, fresh)
            .await
            .unwrap()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_released_claim_can_be_claimed_again(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let user = common::user(&pool, "Ana").await;
    let id = claimed(claim(&pool, user, &hash(1)).await);
    assert!(
        idempotency::release(&pool, user, ACTION, KEY, id)
            .await
            .unwrap()
    );
    assert_eq!(stored(&pool, user).await, None);
    claimed(claim(&pool, user, &hash(1)).await);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_claims_have_one_winner(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let user = common::user(&pool, "Ana").await;
    for round in 0..3 {
        if round > 0 {
            // Abandoned: the racers now compete to take it over.
            back_date(&pool, user, CLAIM + 1).await;
        }
        let results = join_all((0..16).map(|_| {
            let pool = pool.clone();
            async move { claim(&pool, user, &hash(1)).await }
        }))
        .await;
        let winners: Vec<Uuid> = results
            .iter()
            .filter_map(|c| match c {
                Claim::Claimed(id) => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(winners.len(), 1, "round {round}: {results:?}");
        assert!(
            results
                .iter()
                .all(|c| matches!(c, Claim::Claimed(_) | Claim::InProgress)),
            "round {round}: {results:?}"
        );
        assert_eq!(stored(&pool, user).await, Some((winners[0], None)));
    }
}
