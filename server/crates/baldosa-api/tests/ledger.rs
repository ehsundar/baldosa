//! The coin ledger against Postgres (`docs/05-coins-and-rentals.md`, migration 0007): database
//! constraints, the transfer path, grants, vouchers, idempotency, concurrency and `check-ledger`.
#![allow(clippy::unwrap_used)]

mod common;

use baldosa_api::{
    admin,
    coins::{self, Actor, CoinsError, VoucherInput},
    config::Config,
    db::MIGRATOR,
    ledger::{self, MINT, Outcome, REVENUE, TransferError, TransferRequest},
    repo::{ledger as accounts, vouchers},
};
use baldosa_core::{
    ledger::{LedgerError, TransferKind},
    voucher::VoucherError,
};
use common::{CHECK_VIOLATION, UNIQUE_VIOLATION, sqlstate};
use futures::future::join_all;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn config() -> Config {
    Config::defaults().unwrap()
}

const MAX: i64 = 10_000_000_000;

async fn balance(pool: &PgPool, user: Uuid) -> i64 {
    accounts::balance_of(pool, user).await.unwrap()
}

async fn grant(
    pool: &PgPool,
    user: Uuid,
    amount: i64,
    key: &str,
) -> Result<coins::Granted, CoinsError> {
    coins::grant(pool, &config(), Actor::Cli, user, amount, "Welcome!", key).await
}

async fn issues(pool: &PgPool) -> Vec<String> {
    accounts::check_snapshot(pool).await.unwrap()
}

async fn voucher(pool: &PgPool, amount: i64, max: i32) -> vouchers::Voucher {
    coins::create_voucher(
        pool,
        &config(),
        Actor::Cli,
        &VoucherInput {
            code: None,
            amount,
            max_redemptions: max,
            expires_on: None,
            note: None,
        },
        None,
    )
    .await
    .unwrap()
    .0
}

// --- Database constraints -------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn system_accounts_exist_and_start_balanced(pool: PgPool) {
    let kinds: Vec<String> = sqlx::query_scalar!("SELECT kind FROM accounts ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(kinds, ["mint", "revenue"]);
    let ids: Vec<Uuid> = sqlx::query_scalar!("SELECT id FROM accounts ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(ids, [MINT, REVENUE]);
    assert!(issues(&pool).await.is_empty());
}

async fn raw_transfer(tx: &mut sqlx::PgConnection, key: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query!(
        "INSERT INTO transfers (id, kind, idempotency_key, request_hash) VALUES ($1, 'grant', $2, $3)",
        id,
        key,
        &[0u8; 32][..]
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    id
}

async fn raw_posting(
    tx: &mut sqlx::PgConnection,
    t: Uuid,
    account: Uuid,
    amount: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query!(
        "INSERT INTO postings (transfer_id, account_id, amount) VALUES ($1, $2, $3)",
        t,
        account,
        amount
    )
    .execute(&mut *tx)
    .await
    .map(|_| ())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn unbalanced_transfers_fail_at_commit(pool: PgPool) {
    let user = common::user(&pool, "Ana").await;
    let mut tx = pool.begin().await.unwrap();
    let account = accounts::ensure_member_account(&mut tx, user)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // Unbalanced.
    let mut tx = pool.begin().await.unwrap();
    let t = raw_transfer(&mut tx, "k1").await;
    raw_posting(&mut tx, t, MINT, -5).await.unwrap();
    raw_posting(&mut tx, t, account, 4).await.unwrap();
    let err = tx.commit().await.unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));

    // A transfer with a single posting (necessarily unbalanced) and one with none.
    let mut tx = pool.begin().await.unwrap();
    raw_transfer(&mut tx, "k2").await;
    let err = tx.commit().await.unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));

    // Zero postings are refused at once.
    let mut tx = pool.begin().await.unwrap();
    let t = raw_transfer(&mut tx, "k3").await;
    let err = raw_posting(&mut tx, t, MINT, 0).await.unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    drop(tx);

    // Balanced: the trigger moves both balances.
    let mut tx = pool.begin().await.unwrap();
    let t = raw_transfer(&mut tx, "k4").await;
    raw_posting(&mut tx, t, MINT, -5).await.unwrap();
    raw_posting(&mut tx, t, account, 5).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(balance(&pool, user).await, 5);
    assert!(issues(&pool).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn member_balances_never_go_negative_in_the_database(pool: PgPool) {
    let user = common::user(&pool, "Ana").await;
    let mut tx = pool.begin().await.unwrap();
    let account = accounts::ensure_member_account(&mut tx, user)
        .await
        .unwrap();
    let t = raw_transfer(&mut tx, "overdraft").await;
    let err = raw_posting(&mut tx, t, account, -1).await.unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn balances_change_only_through_postings_and_rows_are_immutable(pool: PgPool) {
    let user = common::user(&pool, "Ana").await;
    grant(&pool, user, 100, "k").await.unwrap();
    for sql in [
        "UPDATE accounts SET balance = balance + 1 WHERE kind = 'revenue'",
        "UPDATE accounts SET kind = 'revenue' WHERE kind = 'mint'",
        "UPDATE postings SET amount = amount * 2",
        "DELETE FROM postings",
        "UPDATE transfers SET memo = 'x'",
        "DELETE FROM transfers",
        "DELETE FROM accounts WHERE kind = 'member'",
        "UPDATE audit_log SET action = 'x'",
        "DELETE FROM audit_log",
        "TRUNCATE postings CASCADE",
        "TRUNCATE audit_log",
    ] {
        let err = sqlx::query(sql).execute(&pool).await.unwrap_err();
        assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION), "{sql}");
    }
    let err = sqlx::query("INSERT INTO accounts (id, kind, balance) VALUES ($1, 'mint', 0)")
        .bind(Uuid::now_v7())
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        sqlstate(&err).as_deref(),
        Some(UNIQUE_VIOLATION),
        "one mint"
    );
    let err = sqlx::query(
        "INSERT INTO accounts (id, user_id, kind, balance) VALUES ($1, $2, 'member', 5)",
    )
    .bind(Uuid::now_v7())
    .bind(common::user(&pool, "Bo").await)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        sqlstate(&err).as_deref(),
        Some(CHECK_VIOLATION),
        "accounts start empty"
    );
    // A user who ever held coins cannot be hard-deleted: ledger rows are kept.
    let err = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        sqlstate(&err).as_deref(),
        Some(common::FOREIGN_KEY_VIOLATION)
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn committed_transfers_cannot_gain_postings(pool: PgPool) {
    let ana = common::user(&pool, "Ana").await;
    let bo = common::user(&pool, "Bo").await;
    let g = grant(&pool, ana, 100, "k").await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    let bo_account = accounts::ensure_member_account(&mut tx, bo).await.unwrap();
    tx.commit().await.unwrap();
    // A balanced pair added to an old transfer would still sum to zero: the trigger refuses it.
    let mut tx = pool.begin().await.unwrap();
    let err = raw_posting(&mut tx, g.transfer_id, MINT, -50)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    drop(tx);
    let mut tx = pool.begin().await.unwrap();
    let err = raw_posting(&mut tx, g.transfer_id, bo_account, 50)
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    drop(tx);
    // Nor can a transfer be back- or forward-dated to look like it belongs to this transaction.
    for created_at in [
        OffsetDateTime::now_utc() - Duration::days(1),
        OffsetDateTime::now_utc() + Duration::days(1),
    ] {
        let err = sqlx::query!(
            "INSERT INTO transfers (id, kind, idempotency_key, request_hash, created_at)
             VALUES ($1, 'grant', 'dated', $2, $3)",
            Uuid::now_v7(),
            &[0u8; 32][..],
            created_at
        )
        .execute(&pool)
        .await
        .unwrap_err();
        assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
    }
    // A new transfer with its postings in one transaction is still fine.
    let mut tx = pool.begin().await.unwrap();
    let t = raw_transfer(&mut tx, "manual").await;
    raw_posting(&mut tx, t, MINT, -5).await.unwrap();
    raw_posting(&mut tx, t, bo_account, 5).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(balance(&pool, ana).await, 100);
    assert_eq!(balance(&pool, bo).await, 5);
    assert!(issues(&pool).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn voucher_redemptions_are_capped_in_the_database(pool: PgPool) {
    let v = voucher(&pool, 10, 1).await;
    let ana = common::user(&pool, "Ana").await;
    let bo = common::user(&pool, "Bo").await;
    coins::redeem(&pool, &config(), ana, &v.code, "a")
        .await
        .unwrap();
    // Bypass the service: the CHECK on redeemed_count still refuses a second redemption.
    let mut tx = pool.begin().await.unwrap();
    let t = raw_transfer(&mut tx, "manual").await;
    let err = sqlx::query!(
        "INSERT INTO voucher_redemptions (voucher_id, user_id, transfer_id, request_key) VALUES ($1, $2, $3, 'k')",
        v.id,
        bo,
        t
    )
    .execute(&mut *tx)
    .await
    .unwrap_err();
    assert_eq!(sqlstate(&err).as_deref(), Some(CHECK_VIOLATION));
}

// --- The transfer path ----------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn transfers_check_flows_and_funds(pool: PgPool) {
    let user = common::user(&pool, "Ana").await;
    grant(&pool, user, 100, "g").await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    let account = accounts::ensure_member_account(&mut tx, user)
        .await
        .unwrap();
    let req = |kind, from, to, amount, key: &str| TransferRequest {
        kind,
        idempotency_key: key.to_owned(),
        created_by: None,
        memo: None,
        from,
        to,
        amount,
    };
    // Spending more than the balance.
    let err = ledger::transfer(
        &mut tx,
        &req(TransferKind::Rent, account, REVENUE, 101, "r1"),
        MAX,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        TransferError::Rule(LedgerError::InsufficientFunds {
            balance: 100,
            needed: 1
        })
    ));
    // Wrong flow: grants come from the mint.
    let err = ledger::transfer(
        &mut tx,
        &req(TransferKind::Grant, REVENUE, account, 1, "r2"),
        MAX,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        TransferError::Rule(LedgerError::WrongAccounts { .. })
    ));
    // The balance ceiling.
    let err = ledger::transfer(
        &mut tx,
        &req(TransferKind::Grant, MINT, account, 1, "r3"),
        100,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        TransferError::Rule(LedgerError::BalanceCap { max: 100 })
    ));
    // Spend exactly the balance, then a refund.
    let spent = ledger::transfer(
        &mut tx,
        &req(TransferKind::Rent, account, REVENUE, 100, "r4"),
        MAX,
    )
    .await
    .unwrap();
    assert!(matches!(spent, Outcome::Posted(_)));
    ledger::transfer(
        &mut tx,
        &req(TransferKind::Refund, REVENUE, account, 40, "r5"),
        MAX,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(balance(&pool, user).await, 40);
    assert_eq!(accounts::totals(&pool).await.unwrap(), (100, 60));
    assert!(issues(&pool).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn grants_are_idempotent_and_audited(pool: PgPool) {
    let user = common::user(&pool, "Ana").await;
    let first = grant(&pool, user, 200, "key-1").await.unwrap();
    assert!(!first.replayed);
    assert_eq!(first.balance, 200);
    let again = grant(&pool, user, 200, "key-1").await.unwrap();
    assert!(again.replayed);
    assert_eq!(again.transfer_id, first.transfer_id);
    assert_eq!(balance(&pool, user).await, 200, "applied once");
    let err = grant(&pool, user, 300, "key-1").await.unwrap_err();
    assert!(matches!(err, CoinsError::IdempotencyConflict));
    grant(&pool, user, 300, "key-2").await.unwrap();
    assert_eq!(balance(&pool, user).await, 500);

    let audit: Vec<(String, Option<i64>)> = sqlx::query!(
        "SELECT action, (details->>'amount')::bigint AS amount FROM audit_log ORDER BY id"
    )
    .fetch_all(&pool)
    .await
    .unwrap()
    .into_iter()
    .map(|r| (r.action, r.amount))
    .collect();
    assert_eq!(
        audit,
        [
            ("grant".to_owned(), Some(200)),
            ("grant".to_owned(), Some(300))
        ]
    );
    // Caps from [limits.coins] and a required memo.
    let max = config().limits.coins.admin_grant_max;
    assert!(matches!(
        grant(&pool, user, max + 1, "big").await.unwrap_err(),
        CoinsError::Ledger(LedgerError::AmountTooLarge { .. })
    ));
    assert!(matches!(
        grant(&pool, user, 0, "zero").await.unwrap_err(),
        CoinsError::Ledger(LedgerError::NonPositiveAmount)
    ));
    assert!(matches!(
        coins::grant(&pool, &config(), Actor::Cli, user, 5, "  ", "m")
            .await
            .unwrap_err(),
        CoinsError::Memo { .. }
    ));
    assert!(matches!(
        grant(&pool, Uuid::now_v7(), 5, "nobody").await.unwrap_err(),
        CoinsError::NoSuchUser
    ));
}

// --- Vouchers -------------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn vouchers_are_redeemed_once_per_member(pool: PgPool) {
    let v = voucher(&pool, 100, 2).await;
    let ana = common::user(&pool, "Ana").await;
    let bo = common::user(&pool, "Bo").await;
    let cy = common::user(&pool, "Cy").await;
    // Codes are case-insensitive and forgiving about spaces.
    let typed = v.code.to_lowercase().replace('-', " ");
    let r = coins::redeem(&pool, &config(), ana, &typed, "a1")
        .await
        .unwrap();
    assert_eq!((r.amount, r.balance, r.replayed), (100, 100, false));
    // Retry of the same request: same answer, no second credit.
    let r = coins::redeem(&pool, &config(), ana, &v.code, "a1")
        .await
        .unwrap();
    assert!(r.replayed);
    assert_eq!(balance(&pool, ana).await, 100);
    // A new attempt by the same member.
    assert!(matches!(
        coins::redeem(&pool, &config(), ana, &v.code, "a2")
            .await
            .unwrap_err(),
        CoinsError::AlreadyRedeemed
    ));
    coins::redeem(&pool, &config(), bo, &v.code, "b1")
        .await
        .unwrap();
    assert!(matches!(
        coins::redeem(&pool, &config(), cy, &v.code, "c1")
            .await
            .unwrap_err(),
        CoinsError::Voucher(VoucherError::Exhausted)
    ));
    assert!(matches!(
        coins::redeem(&pool, &config(), cy, "NOPE-NOPE-0000", "c2")
            .await
            .unwrap_err(),
        CoinsError::UnknownCode
    ));
    assert!(matches!(
        coins::redeem(&pool, &config(), cy, "!", "c3")
            .await
            .unwrap_err(),
        CoinsError::UnknownCode
    ));
    let count: i32 = sqlx::query_scalar!("SELECT redeemed_count FROM vouchers WHERE id = $1", v.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
    assert!(issues(&pool).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn disabled_and_expired_vouchers_are_refused(pool: PgPool) {
    let ana = common::user(&pool, "Ana").await;
    let v = voucher(&pool, 10, 5).await;
    assert!(
        coins::disable_voucher(&pool, Actor::Cli, v.id)
            .await
            .unwrap()
    );
    assert!(
        !coins::disable_voucher(&pool, Actor::Cli, v.id)
            .await
            .unwrap(),
        "already"
    );
    assert!(matches!(
        coins::redeem(&pool, &config(), ana, &v.code, "k")
            .await
            .unwrap_err(),
        CoinsError::Voucher(VoucherError::Disabled)
    ));
    assert!(matches!(
        coins::disable_voucher(&pool, Actor::Cli, Uuid::now_v7())
            .await
            .unwrap_err(),
        CoinsError::NoSuchVoucher
    ));

    let today = OffsetDateTime::now_utc().date();
    let (e, _) = coins::create_voucher(
        &pool,
        &config(),
        Actor::Cli,
        &VoucherInput {
            code: Some("old-news".into()),
            amount: 10,
            max_redemptions: 5,
            expires_on: Some(today),
            note: Some("work".into()),
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(e.code, "OLD-NEWS");
    // Make it expire (the CHECK only wants expiry after creation).
    sqlx::query!(
        "UPDATE vouchers SET expires_at = created_at + interval '1 microsecond' WHERE id = $1",
        e.id
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        coins::redeem(&pool, &config(), ana, "old news", "k2")
            .await
            .unwrap_err(),
        CoinsError::Voucher(VoucherError::Expired)
    ));
    // Creation rules.
    let bad = |input: VoucherInput| {
        let pool = pool.clone();
        async move { coins::create_voucher(&pool, &config(), Actor::Cli, &input, None).await }
    };
    let base = VoucherInput {
        code: Some("OLD-NEWS".into()),
        amount: 10,
        max_redemptions: 1,
        expires_on: None,
        note: None,
    };
    assert!(matches!(
        bad(base.clone()).await.unwrap_err(),
        CoinsError::CodeTaken
    ));
    assert!(matches!(
        bad(VoucherInput {
            code: Some("ab".into()),
            ..base.clone()
        })
        .await
        .unwrap_err(),
        CoinsError::Voucher(VoucherError::BadCode { .. })
    ));
    assert!(matches!(
        bad(VoucherInput {
            code: None,
            amount: 0,
            ..base.clone()
        })
        .await
        .unwrap_err(),
        CoinsError::Voucher(VoucherError::BadAmount { .. })
    ));
    assert!(matches!(
        bad(VoucherInput {
            code: None,
            max_redemptions: 0,
            ..base.clone()
        })
        .await
        .unwrap_err(),
        CoinsError::Voucher(VoucherError::BadMaxRedemptions { .. })
    ));
    assert!(matches!(
        bad(VoucherInput {
            code: None,
            expires_on: Some(today - Duration::days(1)),
            ..base
        })
        .await
        .unwrap_err(),
        CoinsError::Voucher(VoucherError::ExpiryInPast)
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn voucher_creation_is_idempotent_per_key(pool: PgPool) {
    let admin = common::user(&pool, "Boss").await;
    let input = VoucherInput {
        code: None,
        amount: 10,
        max_redemptions: 1,
        expires_on: None,
        note: None,
    };
    let actor = Actor::Admin(admin);
    let (a, replayed_a) = coins::create_voucher(&pool, &config(), actor, &input, Some("k"))
        .await
        .unwrap();
    let (b, replayed_b) = coins::create_voucher(&pool, &config(), actor, &input, Some("k"))
        .await
        .unwrap();
    assert_eq!((a.id, replayed_a, replayed_b), (b.id, false, true));
    let n: i64 = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!" FROM vouchers"#)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
    // The same key with other terms is refused, not answered with the first voucher.
    let other = VoucherInput {
        amount: 11,
        ..input.clone()
    };
    assert!(matches!(
        coins::create_voucher(&pool, &config(), actor, &other, Some("k"))
            .await
            .unwrap_err(),
        CoinsError::IdempotencyConflict
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn retried_voucher_creation_with_a_typed_code_replays(pool: PgPool) {
    let admin = common::user(&pool, "Boss").await;
    let actor = Actor::Admin(admin);
    let input = VoucherInput {
        code: Some("fiesta".into()),
        amount: 10,
        max_redemptions: 2,
        expires_on: None,
        note: Some(" family ".into()),
    };
    // Racing retries of one request: the code clash is recognised as our own voucher.
    let results = join_all((0..8).map(|_| {
        let pool = pool.clone();
        let input = input.clone();
        async move { coins::create_voucher(&pool, &config(), actor, &input, Some("k")).await }
    }))
    .await;
    let made: Vec<_> = results.into_iter().map(Result::unwrap).collect();
    assert_eq!(made.iter().filter(|(_, replayed)| !replayed).count(), 1);
    assert!(made.iter().all(|(v, _)| v.id == made[0].0.id));
    // Same terms written differently (case, spacing) are the same request.
    let again = VoucherInput {
        code: Some(" FIESTA ".into()),
        note: Some("family".into()),
        ..input.clone()
    };
    let (v, replayed) = coins::create_voucher(&pool, &config(), actor, &again, Some("k"))
        .await
        .unwrap();
    assert!(replayed && v.code == "FIESTA");
    // Another key for the same code: the code is taken.
    assert!(matches!(
        coins::create_voucher(&pool, &config(), actor, &input, Some("k2"))
            .await
            .unwrap_err(),
        CoinsError::CodeTaken
    ));
    // The same key with another code: refused even though that code is free.
    let other = VoucherInput {
        code: Some("OTRA".into()),
        ..input
    };
    assert!(matches!(
        coins::create_voucher(&pool, &config(), actor, &other, Some("k"))
            .await
            .unwrap_err(),
        CoinsError::IdempotencyConflict
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn generated_codes_fit_the_configured_caps(pool: PgPool) {
    let input = VoucherInput {
        code: None,
        amount: 10,
        max_redemptions: 1,
        expires_on: None,
        note: None,
    };
    let mut c = config();
    for _ in 0..32 {
        let (v, _) = coins::create_voucher(&pool, &c, Actor::Cli, &input, None)
            .await
            .unwrap();
        let len = v.code.len() as u32;
        assert!((c.limits.coins.voucher_code_min..=c.limits.coins.voucher_code_max).contains(&len));
        assert!(
            (baldosa_core::voucher::GENERATED_CODE_MIN_LEN
                ..=baldosa_core::voucher::GENERATED_CODE_MAX_LEN)
                .contains(&len)
        );
    }
    // A configuration that `validate` would refuse never yields a code members cannot type in.
    c.limits.coins.voucher_code_max = baldosa_core::voucher::GENERATED_CODE_MIN_LEN - 1;
    assert!(c.validate().is_err());
    assert!(matches!(
        coins::create_voucher(&pool, &c, Actor::Cli, &input, None)
            .await
            .unwrap_err(),
        CoinsError::Voucher(VoucherError::BadCode { .. })
    ));
}

// --- Concurrency ----------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn parallel_redemptions_of_a_single_use_voucher_credit_once(pool: PgPool) {
    let v = voucher(&pool, 50, 1).await;
    let mut members = Vec::new();
    for i in 0..8 {
        members.push(common::user(&pool, &format!("M{i}")).await);
    }
    let results = join_all(members.iter().map(|m| {
        let (pool, code, m) = (pool.clone(), v.code.clone(), *m);
        tokio::spawn(async move { coins::redeem(&pool, &config(), m, &code, "k").await })
    }))
    .await;
    let ok = results.iter().filter(|r| matches!(r, Ok(Ok(_)))).count();
    let exhausted = results
        .iter()
        .filter(|r| matches!(r, Ok(Err(CoinsError::Voucher(VoucherError::Exhausted)))))
        .count();
    assert_eq!((ok, exhausted), (1, 7), "{results:?}");
    let (issued, _) = accounts::totals(&pool).await.unwrap();
    assert_eq!(issued, 50);
    assert!(issues(&pool).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn one_member_racing_a_voucher_with_many_keys_gets_it_once(pool: PgPool) {
    let v = voucher(&pool, 50, 10).await;
    let ana = common::user(&pool, "Ana").await;
    let results = join_all((0..6).map(|i| {
        let (pool, code) = (pool.clone(), v.code.clone());
        tokio::spawn(
            async move { coins::redeem(&pool, &config(), ana, &code, &format!("k{i}")).await },
        )
    }))
    .await;
    let ok = results.iter().filter(|r| matches!(r, Ok(Ok(_)))).count();
    assert_eq!(ok, 1, "{results:?}");
    assert_eq!(balance(&pool, ana).await, 50);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn parallel_grants_and_spends_never_double_apply_or_overdraw(pool: PgPool) {
    let ana = common::user(&pool, "Ana").await;
    // Same key from many tasks: applied once.
    let same = join_all((0..6).map(|_| {
        let pool = pool.clone();
        tokio::spawn(async move { grant(&pool, ana, 100, "same").await })
    }))
    .await;
    assert!(same.iter().all(|r| matches!(r, Ok(Ok(_)))), "{same:?}");
    assert_eq!(
        same.iter()
            .filter(|r| matches!(r, Ok(Ok(g)) if !g.replayed))
            .count(),
        1
    );
    assert_eq!(balance(&pool, ana).await, 100);
    // Distinct keys: every grant lands.
    join_all((0..6).map(|i| {
        let pool = pool.clone();
        tokio::spawn(async move { grant(&pool, ana, 10, &format!("g{i}")).await.unwrap() })
    }))
    .await;
    assert_eq!(balance(&pool, ana).await, 160);
    // Parallel spends of 50 from 160: exactly three succeed, the balance never goes negative.
    let mut tx = pool.begin().await.unwrap();
    let account = accounts::ensure_member_account(&mut tx, ana).await.unwrap();
    tx.commit().await.unwrap();
    let spends = join_all((0..8).map(|i| {
        let pool = pool.clone();
        tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap();
            let r = ledger::transfer(
                &mut tx,
                &TransferRequest {
                    kind: TransferKind::Rent,
                    idempotency_key: format!("rent:{i}"),
                    created_by: None,
                    memo: None,
                    from: account,
                    to: REVENUE,
                    amount: 50,
                },
                MAX,
            )
            .await;
            if r.is_ok() {
                tx.commit().await.unwrap();
            }
            r
        })
    }))
    .await;
    let ok = spends.iter().filter(|r| matches!(r, Ok(Ok(_)))).count();
    let short = spends
        .iter()
        .filter(|r| {
            matches!(
                r,
                Ok(Err(TransferError::Rule(
                    LedgerError::InsufficientFunds { .. }
                )))
            )
        })
        .count();
    assert_eq!((ok, short), (3, 5), "{spends:?}");
    assert_eq!(balance(&pool, ana).await, 10);
    assert!(issues(&pool).await.is_empty());
}

// --- check-ledger ---------------------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn check_ledger_detects_a_corrupted_balance(pool: PgPool) {
    let ana = common::user(&pool, "Ana").await;
    grant(&pool, ana, 100, "k").await.unwrap();
    assert!(issues(&pool).await.is_empty());
    // Only an operator bypassing the guard trigger can do this.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE accounts DISABLE TRIGGER accounts_balance_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query!(
        "UPDATE accounts SET balance = balance + 7 WHERE user_id = $1",
        ana
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE accounts ENABLE TRIGGER accounts_balance_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let found = issues(&pool).await;
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("balances sum to 7"), "{found:?}");
    assert!(
        found[1].contains("has balance 107 but its postings sum to 100"),
        "{found:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn check_ledger_detects_negative_balances_and_voucher_counts(pool: PgPool) {
    let ana = common::user(&pool, "Ana").await;
    let v = voucher(&pool, 10, 3).await;
    coins::redeem(&pool, &config(), ana, &v.code, "k")
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    for sql in [
        "ALTER TABLE accounts DISABLE TRIGGER accounts_balance_guard",
        "ALTER TABLE accounts DROP CONSTRAINT member_balance_non_negative",
        "UPDATE accounts SET balance = -1 WHERE kind = 'member'",
        "UPDATE vouchers SET redeemed_count = 2",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let found = issues(&pool).await.join("\n");
    assert!(found.contains("negative balance -1"), "{found}");
    assert!(
        found.contains(&format!(
            "voucher {} counts 2 redemptions but has 1",
            v.code
        )),
        "{found}"
    );
}

// --- Welcome bonus and suspension ------------------------------------------------------------------

#[sqlx::test(migrator = "MIGRATOR")]
async fn welcome_bonus_is_paid_once_when_configured(pool: PgPool) {
    let mut c = config();
    let ana = baldosa_api::auth::sign_in_dev(&pool, &c, "ana@example.com", None, false)
        .await
        .unwrap();
    assert_eq!(balance(&pool, ana.id).await, 0, "off by default");
    c.coins.welcome_bonus = 25;
    let bo = baldosa_api::auth::sign_in_dev(&pool, &c, "bo@example.com", None, false)
        .await
        .unwrap();
    assert_eq!(balance(&pool, bo.id).await, 25);
    baldosa_api::auth::sign_in_dev(&pool, &c, "bo@example.com", None, false)
        .await
        .unwrap();
    assert_eq!(balance(&pool, bo.id).await, 25, "only for new users");
    assert!(issues(&pool).await.is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn suspension_is_audited_and_revokes_sessions(pool: PgPool) {
    common::world(&pool).await;
    let admin_id = common::user(&pool, "Boss").await;
    let ana = common::user(&pool, "Ana").await;
    let image = common::ready_image(&pool, ana, "#3B82F6").await;
    common::placed_listing(&pool, ana, "Bakery", &[image], (3, -4)).await;
    sqlx::query!(
        "INSERT INTO sessions (id, user_id, token_hash, client, expires_at) VALUES ($1, $2, $3, 'web', now() + interval '1 day')",
        Uuid::now_v7(),
        ana,
        &[1u8; 32][..]
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        admin::suspend(&pool, Actor::Admin(admin_id), admin_id)
            .await
            .unwrap_err(),
        admin::AdminError::SelfSuspension
    ));
    let c = admin::suspend(&pool, Actor::Admin(admin_id), ana)
        .await
        .unwrap();
    assert!(c.changed);
    assert!(c.queued.unpublished.len() == 1 && !c.queued.chunks.is_empty());
    let sessions: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "n!" FROM sessions WHERE user_id = $1"#,
        ana
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sessions, 0);
    assert!(
        !admin::suspend(&pool, Actor::Cli, ana)
            .await
            .unwrap()
            .changed
    );
    let c = admin::reactivate(&pool, Actor::Cli, ana).await.unwrap();
    assert!(c.changed && c.queued.listings.len() == 1);
    let actions: Vec<(String, Option<Uuid>)> =
        sqlx::query!("SELECT action, actor_id FROM audit_log ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.action, r.actor_id))
            .collect();
    assert_eq!(
        actions,
        [
            ("user.suspend".to_owned(), Some(admin_id)),
            ("user.reactivate".to_owned(), None)
        ]
    );
}
