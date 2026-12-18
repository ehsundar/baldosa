//! `baldosa identity …`: identity's commands (kit/docs/app-template.md §3).

use std::process::ExitCode;

use clap::Subcommand;

use crate::{
    config::Config,
    events::{CreatedBy, Origin},
    people, repo, signing,
};

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Apply pending migrations (identity's and the bus's) and exit.
    Migrate,
    /// Print a new Ed25519 signing key (`identity.signing.private_key`, for the secrets file) and its
    /// public key.
    Keygen,
    /// People and roles, for the operator.
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum AdminCommand {
    /// Suspend a user by email (ends every session).
    Suspend { email: String },
    /// Restore a suspended user by email.
    Restore { email: String },
    /// Create a person by email before they sign in (ADR-0031), as `invited`; their first sign-in with
    /// that verified email claims the row. Prints their id. Sends nothing by itself: messaging reacts
    /// to `user.created`.
    Invite {
        email: String,
        #[arg(long)]
        name: Option<String>,
        /// `imported` instead of `invited` (from a list whose consent is recorded elsewhere).
        #[arg(long)]
        imported: bool,
    },
    /// Erase a person who never signed in (refuses anyone who did); its `identity.user.erased` is on the bus.
    Erase { email: String },
    /// Grant a role defined under [roles] (`member`, `admin`, `cms.editor`…) to a user by email
    /// (ADR-0023). Running services see it within limits.verify_cache_secs.
    Grant { email: String, role: String },
    /// Revoke a role from a user by email.
    Revoke { email: String, role: String },
    /// Without an email: every role and its permissions. With one: that user's roles and what they
    /// grant in each app.
    Roles { email: Option<String> },
}

pub async fn run(config: Config, command: Command) -> anyhow::Result<ExitCode> {
    let command = match command {
        Command::Keygen => {
            let private = signing::generate_private_key()?;
            println!("# in [identity.signing] of the secrets file:");
            println!("private_key = \"{private}\"");
            println!("# public key (for signing.previous_public_keys after the next rotation):");
            println!("# {}", signing::public_key_of(&private)?);
            return Ok(ExitCode::SUCCESS);
        }
        Command::Migrate => {
            let db = crate::connect(&config).await?;
            crate::migrate(&db).await?;
            tracing::info!("migrations applied");
            return Ok(ExitCode::SUCCESS);
        }
        Command::Admin { command } => command,
    };
    let db = crate::connect(&config).await?;
    let publisher = bus::Publisher::new(crate::SCHEMA, config.limits.bus.clone());
    match command {
        AdminCommand::Suspend { email } => report(
            repo::set_status_by_email(&db, &publisher, &email, "suspended").await?,
            "suspended",
        ),
        AdminCommand::Restore { email } => report(
            repo::set_status_by_email(&db, &publisher, &email, "active").await?,
            "restored",
        ),
        AdminCommand::Invite {
            email,
            name,
            imported,
        } => {
            let origin = if imported {
                Origin::Imported
            } else {
                Origin::Invited
            };
            let c = people::create(
                &db,
                &publisher,
                &config,
                &email,
                name.as_deref(),
                origin,
                CreatedBy {
                    app: crate::admin::APP,
                    user: None,
                },
            )
            .await?;
            match (c.created, c.user.first_sign_in_at) {
                (true, _) => println!("created {} ({})", c.user.id, origin.as_str()),
                (false, Some(_)) => println!("already a member: {}", c.user.id),
                (false, None) => println!("already created, not signed in yet: {}", c.user.id),
            }
        }
        AdminCommand::Erase { email } => {
            let mut conn = db.acquire().await?;
            match repo::user_by_email(&mut conn, &email).await? {
                None => println!("no user with that email"),
                Some(u) if u.first_sign_in_at.is_some() => {
                    anyhow::bail!(
                        "{} has signed in; only people who never did can be erased",
                        u.id
                    )
                }
                Some(u) => {
                    if people::erase(&db, &publisher, u.id).await? {
                        println!("erased {}", u.id);
                    } else {
                        println!("{} could not be erased (signed in meanwhile?)", u.id);
                    }
                }
            }
        }
        AdminCommand::Grant { email, role } => {
            anyhow::ensure!(
                config.roles.contains_key(&role),
                "no role {role:?} in the configuration; `baldosa identity admin roles` lists them"
            );
            report(
                repo::grant_role(&db, &email, &role, "cli").await?,
                &format!("granted {role} to"),
            );
        }
        AdminCommand::Revoke { email, role } => {
            if repo::revoke_role(&db, &email, &role).await? {
                println!("revoked {role}");
            } else {
                println!("no user with that email has {role}");
            }
        }
        AdminCommand::Roles { email: None } => {
            for (name, role) in &config.roles {
                let default = if config.default_roles.contains(name) {
                    " (default)"
                } else {
                    ""
                };
                println!("{name}{default}: {}", role.description);
                println!("    {}", role.permissions.join(", "));
            }
        }
        AdminCommand::Roles { email: Some(email) } => {
            match repo::roles_by_email(&db, &email).await? {
                Some((id, roles)) if roles.is_empty() => println!("user {id} has no roles"),
                Some((id, roles)) => {
                    println!("user {id}: {}", roles.join(", "));
                    for app in config.apps.keys() {
                        let p = config.permissions_for(&roles, app);
                        if !p.is_empty() {
                            println!("    {app}: {}", p.join(", "));
                        }
                    }
                }
                None => println!("no user with that email"),
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn report(id: Option<uuid::Uuid>, what: &str) {
    match id {
        Some(id) => println!("{what} user {id}"),
        None => println!("no user with that email"),
    }
}
