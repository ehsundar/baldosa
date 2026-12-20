//! Database-level invariants of the `users` table (migrations 0001 and 0021). Sessions live in the
//! platform identity service; `users.id` is the platform user id.
#![allow(clippy::unwrap_used)]

use sqlx::PgPool;
use tiles::db::MIGRATOR;
use uuid::Uuid;

const CHECK_VIOLATION: &str = "23514";
const UNIQUE_VIOLATION: &str = "23505";

fn sqlstate(err: &sqlx::Error) -> Option<String> {
    err.as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.into_owned())
}

async fn insert_member(pool: &PgPool, id: Uuid, name: &str) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO members (user_id, display_name) VALUES ($1, $2)",
        id,
        name
    )
    .execute(pool)
    .await
    .map(|_| ())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn new_members_are_not_suspended(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    insert_member(&pool, id, "Ana").await.unwrap();
    let row = sqlx::query!(
        r#"SELECT suspended_at IS NULL AS "active!" FROM members WHERE user_id = $1"#,
        id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(row.active);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn people_status_is_constrained(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO people (id, email) VALUES ($1, 'ana@example.com')",
        id
    )
    .execute(&pool)
    .await
    .unwrap();
    let err = sqlx::query!("UPDATE people SET status = 'deleted' WHERE id = $1", id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn one_member_row_per_platform_user_and_no_users_table(pool: PgPool) {
    bus::migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    insert_member(&pool, id, "A").await.unwrap();
    let dup = insert_member(&pool, id, "B").await.unwrap_err();
    assert_eq!(sqlstate(&dup).as_deref(), Some(UNIQUE_VIOLATION));
    // ADR-0037: Baldosa keeps no users table.
    let users: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM information_schema.tables
           WHERE table_schema = current_schema() AND table_name = 'users'"#
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(users, 0);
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
