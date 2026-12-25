//! `baldosa tiles admin grant | user` (`tiles/docs/api.md` §4,
//! `tiles/docs/runbooks/admin-operations.md`): the same services as the admin screens, with the CLI as the
//! (null) audit actor.

use std::process::ExitCode;

use crate::{
    admin,
    coins::{self, Actor},
    config::Config,
    repo::members,
    store::client::StoreClient,
};
use anyhow::{Context, bail};
use sqlx::PgPool;
use uuid::Uuid;

use super::{AdminCommand, UserCommand};

async fn find_user(pool: &PgPool, user: &str) -> anyhow::Result<members::UserSummary> {
    let found = match user.parse::<Uuid>() {
        Ok(id) => members::summary(pool, id).await?,
        Err(_) => members::by_email(pool, user).await?,
    };
    found.with_context(|| format!("no user {user:?} (they must sign in once first)"))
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
        AdminCommand::User { command } => {
            let (name, user) = match &command {
                UserCommand::Show { user } => ("show", user),
                UserCommand::Suspend { user } => ("suspend", user),
                UserCommand::Reactivate { user } => ("reactivate", user),
            };
            let u = find_user(pool, user).await?;
            let change = match name {
                "suspend" => {
                    Some(admin::suspend(pool, &config.limits.bus, Actor::Cli, u.id).await?)
                }
                "reactivate" => {
                    Some(admin::reactivate(pool, &config.limits.bus, Actor::Cli, u.id).await?)
                }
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
            }
            let u = find_user(pool, user).await?;
            println!(
                "{} <{}> id {} status {}{} balance {}",
                u.display_name,
                u.email,
                u.id,
                if u.active { "active" } else { "suspended" },
                if u.platform_suspended {
                    " (suspended on the platform)"
                } else {
                    ""
                },
                match StoreClient::new(config).balance(u.id).await {
                    Ok(b) => b.to_string(),
                    Err(e) => format!("unavailable ({e})"),
                }
            );
        }
        AdminCommand::World { .. }
        | AdminCommand::Publish { .. }
        | AdminCommand::Media { .. }
        | AdminCommand::Samples { .. }
        | AdminCommand::Listing { .. }
        | AdminCommand::Sweep => {
            bail!("handled by main")
        }
    }
    Ok(ExitCode::SUCCESS)
}
