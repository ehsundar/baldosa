//! `baldosa serve`: start apps and run their roles until SIGTERM or Ctrl-C (kit/docs/app-template.md §2).
//!
//! Each chosen app is started in turn (`kit::App::start`), then its roles run as tasks: `http`
//! (`serve`) and `bus` (`consume`). A role that fails, or an HTTP role that ends on its own, stops the
//! whole process with a failure, so that systemd restarts it; a bus role may end at once when the app
//! has nothing to consume.

use std::{process::ExitCode, sync::Arc};

use anyhow::ensure;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{apps, config::Tree};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Apps to run (default: `[serve] apps`, else every app compiled in).
    pub apps: Vec<String>,
    /// Run the HTTP role (listeners). With neither flag: `[serve] http` and `bus` (both by default).
    #[arg(long)]
    pub http: bool,
    /// Run the bus role (subscriptions, schedules and other background work).
    #[arg(long)]
    pub bus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Http,
    Bus,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::Http => "http",
            Role::Bus => "bus",
        }
    }
}

type Outcome = (&'static str, Role, anyhow::Result<()>);

/// The roles being run, and how to stop them.
pub struct Running {
    http: bool,
    bus: bool,
    shutdown: kit::Shutdown,
    tasks: JoinSet<Outcome>,
}

impl Running {
    /// Starts app `A` and spawns the chosen roles.
    pub async fn start<A: kit::App>(&mut self, tree: &Tree) -> anyhow::Result<()> {
        let config = tree.app::<A>()?;
        let span = tracing::info_span!("app", app = A::NAME);
        let app = Arc::new(
            A::start(config)
                .instrument(span.clone())
                .await
                .map_err(|e| e.context(format!("starting {}", A::NAME)))?,
        );
        if self.http {
            let (app, shutdown) = (Arc::clone(&app), self.shutdown.clone());
            self.tasks.spawn(
                async move { (A::NAME, Role::Http, app.serve(shutdown).await) }
                    .instrument(span.clone()),
            );
        }
        if self.bus {
            let shutdown = self.shutdown.clone();
            self.tasks.spawn(
                async move { (A::NAME, Role::Bus, app.consume(shutdown).await) }.instrument(span),
            );
        }
        Ok(())
    }
}

/// The apps `serve` runs: those named, else `[serve] apps`, else every app compiled in; each once, in
/// the order given. `check` defaults to the same list, so a deploy checks what it is about to run.
pub fn chosen(tree: &Tree, named: &[String]) -> Vec<String> {
    let mut names: Vec<String> = if !named.is_empty() {
        named.to_vec()
    } else if !tree.process.serve.apps.is_empty() {
        tree.process.serve.apps.clone()
    } else {
        apps::compiled().into_iter().map(str::to_owned).collect()
    };
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names
}

pub async fn run(tree: &Tree, args: Args) -> anyhow::Result<ExitCode> {
    let names = chosen(tree, &args.apps);
    let (http, bus) = if args.http || args.bus {
        (args.http, args.bus)
    } else {
        (tree.process.serve.http, tree.process.serve.bus)
    };
    ensure!(
        http || bus,
        "nothing to run: neither the http nor the bus role"
    );

    let (trigger, shutdown) = kit::Trigger::new();
    let mut running = Running {
        http,
        bus,
        shutdown: shutdown.clone(),
        tasks: JoinSet::new(),
    };
    for name in &names {
        if let Err(err) = apps::start(name, tree, &mut running).await {
            trigger.fire();
            while running.tasks.join_next().await.is_some() {}
            return Err(err);
        }
    }
    tracing::info!(apps = ?names, http, bus, "running");

    let mut failed = false;
    let signal = signal();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            () = &mut signal, if !shutdown.is_stopping() => {
                tracing::info!("shutdown signal received");
                trigger.fire();
            }
            next = running.tasks.join_next() => match next {
                None => break,
                Some(Ok((app, role, Ok(())))) => {
                    if role == Role::Http && !shutdown.is_stopping() {
                        tracing::error!(app, role = role.as_str(), "ended on its own; stopping");
                        failed = true;
                        trigger.fire();
                    } else {
                        tracing::debug!(app, role = role.as_str(), "ended");
                    }
                }
                Some(Ok((app, role, Err(err)))) => {
                    tracing::error!(app, role = role.as_str(), error = format!("{err:#}"), "failed; stopping");
                    failed = true;
                    trigger.fire();
                }
                Some(Err(err)) => {
                    tracing::error!(error = %err, "a role panicked; stopping");
                    failed = true;
                    trigger.fire();
                }
            }
        }
    }
    tracing::info!("stopped");
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Resolves on Ctrl-C or SIGTERM.
async fn signal() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { () = ctrl_c => {}, () = term => {} }
}

#[cfg(test)]
mod tests {
    use figment::{
        Figment,
        providers::{Format, Toml},
    };

    use super::*;

    fn tree(toml: &str) -> Tree {
        Tree::from_figment(Figment::from(Toml::string(toml))).unwrap()
    }

    #[test]
    fn named_apps_win_then_the_configured_list_then_every_compiled_app() {
        let configured = tree("[serve]\napps = [\"tiles\", \"identity\", \"tiles\"]");
        assert_eq!(chosen(&configured, &["cms".to_owned()]), ["cms"]);
        assert_eq!(chosen(&configured, &[]), ["tiles", "identity"]);
        assert_eq!(chosen(&tree(""), &[]), apps::compiled());
    }
}
