//! Database-level invariants of the `users` table (migrations 0001 and 0021). Sessions live in the
//! platform identity service; `users.id` is the platform user id.
#![allow(clippy::unwrap_used)]

use baldosa_api::db::MIGRATOR;
use sqlx::PgPool;
use uuid::Uuid;

const CHECK_VIOLATION: &str = "23514";
const UNIQUE_VIOLATION: &str = "23505";

fn sqlstate(err: &sqlx::Error) -> Option<String> {
    err.as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned())
}

async fn insert_user(pool: &PgPool, id: Uuid, email: &str) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO users (id, email, display_name) VALUES ($1, $2, $3)",
        id,
        email,
        "Ana"
    )
    .execute(pool)
    .await
    .map(|_| ())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn new_users_are_active_members(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    insert_user(&pool, id, "ana@example.com").await.unwrap();
    let row = sqlx::query!("SELECT role, status FROM users WHERE id = $1", id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.role, "member");
    assert_eq!(row.status, "active");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn role_and_status_are_constrained(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    insert_user(&pool, id, "ana@example.com").await.unwrap();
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
async fn one_row_per_platform_user(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    insert_user(&pool, id, "a@example.com").await.unwrap();
    let dup = insert_user(&pool, id, "b@example.com").await.unwrap_err();
    assert_eq!(sqlstate(&dup).as_deref(), Some(UNIQUE_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn sign_in_tables_are_gone(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let left: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM information_schema.tables
           WHERE table_schema = 'public' AND table_name IN ('sessions', 'auth_nonces')"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}
