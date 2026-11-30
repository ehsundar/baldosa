//! Database-level invariants of the `users` and `sessions` tables (migration 0001).
#![allow(clippy::unwrap_used)]

use baldosa_api::db::MIGRATOR;
use sqlx::PgPool;
use uuid::Uuid;

const CHECK_VIOLATION: &str = "23514";
const UNIQUE_VIOLATION: &str = "23505";
const FOREIGN_KEY_VIOLATION: &str = "23503";

fn sqlstate(err: &sqlx::Error) -> Option<String> {
    err.as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned())
}

async fn insert_user(pool: &PgPool, google_sub: Option<&str>, email: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO users (id, google_sub, email, display_name) VALUES ($1, $2, $3, $4)",
        id,
        google_sub,
        email,
        "Ana"
    )
    .execute(pool)
    .await
    .unwrap();
    id
}

fn token_hash(byte: u8) -> Vec<u8> {
    vec![byte; 32]
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn new_users_are_active_members(pool: PgPool) {
    let id = insert_user(&pool, Some("sub-1"), "ana@example.com").await;
    let row = sqlx::query!("SELECT role, status FROM users WHERE id = $1", id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.role, "member");
    assert_eq!(row.status, "active");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn role_and_status_are_constrained(pool: PgPool) {
    let id = insert_user(&pool, None, "ana@example.com").await;
    let err = sqlx::query!("UPDATE users SET role = 'owner' WHERE id = $1", id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    let err = sqlx::query!("UPDATE users SET status = 'deleted' WHERE id = $1", id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn google_sub_is_unique_but_optional(pool: PgPool) {
    insert_user(&pool, None, "a@example.com").await;
    insert_user(&pool, None, "b@example.com").await;
    insert_user(&pool, Some("sub-1"), "c@example.com").await;
    let err = sqlx::query!(
        "INSERT INTO users (id, google_sub, email, display_name) VALUES ($1, 'sub-1', 'd@example.com', 'D')",
        Uuid::now_v7()
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(UNIQUE_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sessions_belong_to_users_and_cascade(pool: PgPool) {
    let user = insert_user(&pool, Some("sub-1"), "ana@example.com").await;
    sqlx::query!(
        "INSERT INTO sessions (id, user_id, token_hash, client, expires_at)
         VALUES ($1, $2, $3, 'web', now() + interval '30 days')",
        Uuid::now_v7(),
        user,
        token_hash(1)
    )
    .execute(&pool)
    .await
    .unwrap();

    let err = sqlx::query!(
        "INSERT INTO sessions (id, user_id, token_hash, client, expires_at)
         VALUES ($1, $2, $3, 'web', now() + interval '30 days')",
        Uuid::now_v7(),
        Uuid::now_v7(),
        token_hash(2)
    )
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(FOREIGN_KEY_VIOLATION));

    sqlx::query!("DELETE FROM users WHERE id = $1", user)
        .execute(&pool)
        .await
        .unwrap();
    let left = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM sessions"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn session_tokens_are_unique_sha256_hashes(pool: PgPool) {
    let user = insert_user(&pool, Some("sub-1"), "ana@example.com").await;
    let insert = |hash: Vec<u8>, client: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query!(
                "INSERT INTO sessions (id, user_id, token_hash, client, expires_at)
                 VALUES ($1, $2, $3, $4, now() + interval '30 days')",
                Uuid::now_v7(),
                user,
                hash,
                client
            )
            .execute(&pool)
            .await
        }
    };
    insert(token_hash(7), "ios").await.unwrap();
    let dup = insert(token_hash(7), "web").await.unwrap_err();
    assert_eq!(sqlstate(&dup).as_deref(), Some(UNIQUE_VIOLATION));
    let short = insert(vec![1; 16], "web").await.unwrap_err();
    assert_eq!(sqlstate(&short).as_deref(), Some(CHECK_VIOLATION));
    let client = insert(token_hash(8), "android").await.unwrap_err();
    assert_eq!(sqlstate(&client).as_deref(), Some(CHECK_VIOLATION));
}
