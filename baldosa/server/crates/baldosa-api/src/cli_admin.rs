//! `baldosa admin grant | voucher | user | check-ledger | migrate-ledger` (`docs/06-api.md` §4,
//! `docs/runbooks/admin-operations.md`): the same services as the admin screens, with the CLI as the
//! (null) audit actor.

use std::process::ExitCode;

use anyhow::{Context, bail};
use baldosa_api::{
    admin,
    coins::{self, Actor, VoucherInput},
    config::Config,
    ledger_migration,
    repo::{ledger, users, vouchers},
    store::client::StoreClient,
    wallet::{self, Wallet},
};
use sqlx::PgPool;
use time::{Date, macros::format_description};
use uuid::Uuid;

use super::{AdminCommand, UserCommand, VoucherCommand};

async fn find_user(pool: &PgPool, user: &str) -> anyhow::Result<users::UserSummary> {
    let found = match user.parse::<Uuid>() {
        Ok(id) => users::summary(pool, id).await?,
        Err(_) => users::by_email(pool, user).await?,
    };
    found.with_context(|| format!("no user {user:?} (they must sign in once first)"))
}

async fn find_voucher(pool: &PgPool, v: &str) -> anyhow::Result<vouchers::Voucher> {
    let found = match v.parse::<Uuid>() {
        Ok(id) => vouchers::get(pool, id).await?,
        Err(_) => vouchers::by_code(pool, &baldosa_core::voucher::normalise_code(v)).await?,
    };
    found.with_context(|| format!("no voucher {v:?}"))
}

fn new_key() -> String {
    Uuid::now_v7().to_string()
}

pub async fn run(
    pool: &PgPool,
    config: &Config,
    command: AdminCommand,
) -> anyhow::Result<ExitCode> {
    match command {
        AdminCommand::Grant {
            email,
            amount,
            memo,
            idempotency_key,
        } => {
            let user = find_user(pool, &email).await?;
            let key = idempotency_key.unwrap_or_else(new_key);
            let g = coins::grant(pool, config, Actor::Cli, user.id, amount, &memo, &key).await?;
            if g.replayed {
                println!(
                    "already granted under this key (transfer {})",
                    g.transfer_id
                );
            } else {
                println!(
                    "granted {amount} coins to {} (transfer {})",
                    user.email, g.transfer_id
                );
            }
            println!("balance: {}", g.balance);
        }
        AdminCommand::Voucher {
            command:
                VoucherCommand::Create {
                    amount,
                    max,
                    expires,
                    code,
                    note,
                },
        } => {
            let expires_on = expires
                .map(|e| {
                    Date::parse(e.trim(), format_description!("[year]-[month]-[day]"))
                        .with_context(|| format!("--expires {e:?} is not a YYYY-MM-DD date"))
                })
                .transpose()?;
            let (v, _) = coins::create_voucher(
                pool,
                config,
                Actor::Cli,
                &VoucherInput {
                    code,
                    amount,
                    max_redemptions: max,
                    expires_on,
                    note,
                },
                None,
            )
            .await?;
            println!("{}", v.code);
            eprintln!(
                "voucher {}: {} coins, up to {} redemptions, expires {}",
                v.id,
                v.amount,
                v.max_redemptions,
                v.expires_at
                    .map_or_else(|| "never".to_owned(), |e| e.to_string())
            );
        }
        AdminCommand::Voucher {
            command: VoucherCommand::List,
        } => {
            let page = i64::from(config.limits.api.list_page_size);
            let mut before = None;
            loop {
                let rows = vouchers::list(pool, before, page).await?;
                for v in &rows {
                    let state = if v.disabled_at.is_some() {
                        "disabled"
                    } else {
                        "enabled"
                    };
                    println!(
                        "{}\t{} coins\t{}/{} redeemed\texpires {}\t{state}\t{}",
                        v.code,
                        v.amount,
                        v.redeemed_count,
                        v.max_redemptions,
                        v.expires_at
                            .map_or_else(|| "never".to_owned(), |e| e.date().to_string()),
                        v.note.as_deref().unwrap_or_default()
                    );
                }
                match rows.last() {
                    Some(last) if rows.len() as i64 == page => before = Some(last.id),
                    _ => break,
                }
            }
        }
        AdminCommand::Voucher {
            command: VoucherCommand::Disable { voucher },
        } => {
            let v = find_voucher(pool, &voucher).await?;
            if coins::disable_voucher(pool, config, Actor::Cli, v.id).await? {
                println!("disabled {}", v.code);
            } else {
                println!("{} was already disabled", v.code);
            }
        }
        AdminCommand::User { command } => {
            let (name, user) = match &command {
                UserCommand::Show { user } => ("show", user),
                UserCommand::Suspend { user } => ("suspend", user),
                UserCommand::Reactivate { user } => ("reactivate", user),
            };
            let u = find_user(pool, user).await?;
            let change = match name {
                "suspend" => Some(admin::suspend(pool, Actor::Cli, u.id).await?),
                "reactivate" => Some(admin::reactivate(pool, Actor::Cli, u.id).await?),
                _ => None,
            };
            if let Some(c) = change {
                println!(
                    "{} {}{}",
                    if name == "suspend" {
                        "suspended"
                    } else {
                        "reactivated"
                    },
                    u.email,
                    if c.changed { "" } else { " (no change)" }
                );
                if c.changed {
                    println!(
                        "running servers drop their cached copy of the user within auth.user_cache_secs ({} s)",
                        config.auth.user_cache_secs
                    );
                }
            }
            let u = find_user(pool, user).await?;
            println!(
                "{} <{}> id {} role {} status {} balance {}",
                u.display_name,
                u.email,
                u.id,
                u.role.as_str(),
                if u.active { "active" } else { "suspended" },
                match wallet::balance(pool, &Wallet::from_config(config)?, u.id).await {
                    Ok(b) => b.to_string(),
                    Err(e) => format!("unavailable ({e})"),
                }
            );
        }
        AdminCommand::CheckLedger => {
            let issues = ledger::check_snapshot(pool).await?;
            let (issued, spent) = ledger::totals(pool).await?;
            if issues.is_empty() {
                println!("ledger OK: {issued} coins issued, {spent} spent on rentals");
            } else {
                for i in &issues {
                    eprintln!("ledger violation: {i}");
                }
                eprintln!("{} violation(s)", issues.len());
                return Ok(ExitCode::FAILURE);
            }
        }
        AdminCommand::MigrateLedger { dry_run } => {
            let client = StoreClient::new(config);
            if let Some(problem) = client.problem() {
                anyhow::bail!("{problem}");
            }
            match ledger_migration::run(pool, config, &client, dry_run).await {
                Ok(r) => {
                    println!(
                        "{}{} member transfers, {} vouchers, {} members; {} coins issued, {} spent",
                        if r.dry_run {
                            "dry run: would send "
                        } else {
                            ""
                        },
                        r.transfers,
                        r.vouchers,
                        r.members,
                        r.issued,
                        r.spent
                    );
                    if !r.dry_run {
                        println!(
                            "transfers: {} imported, {} already there; vouchers: {} imported, {} \
                             already there",
                            r.imported, r.already, r.vouchers_imported, r.vouchers_already
                        );
                        if let Some(c) = &r.wallet_check {
                            println!(
                                "wallet check OK: {} issued, {} held, {} spent, {} in member wallets",
                                c.issued, c.held, c.spent, c.members_total
                            );
                        }
                        println!(
                            "every balance matches: set store.wallet = \"store\" \
                             (BALDOSA_STORE__WALLET=store) and restart"
                        );
                    }
                }
                Err(e) => {
                    eprintln!("ledger migration refused: {e}");
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        AdminCommand::World { .. }
        | AdminCommand::Publish { .. }
        | AdminCommand::Media { .. }
        | AdminCommand::Listing { .. }
        | AdminCommand::Sweep => {
            bail!("handled by main")
        }
    }
    Ok(ExitCode::SUCCESS)
}
