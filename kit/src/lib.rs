//! The app template (kit/docs/app-template.md, ADR-0033).
//!
//! Every server app is a library crate with one type implementing [`App`]; the `baldosa` binary loads
//! its configuration, starts it and runs its roles ([`App::serve`], [`App::consume`]) or one of its
//! commands ([`App::command`]). Apps never install a logging subscriber or listen for signals: the
//! binary does, and tells them to stop through [`Shutdown`].

pub mod db;
pub mod people;

use std::{future::Future, process::ExitCode};

pub use figment::Figment;
use tokio::sync::watch;

/// One server app.
pub trait App: Sized + Send + Sync + 'static {
    /// The app's name: its config section (`[store]`, `BALDOSA_STORE__…`), its command (`baldosa
    /// store …`), and in production its OS user, database and unit (`baldosa@store`).
    const NAME: &'static str;
    /// The compiled-in `config/default.toml`: every key, with its development value.
    const DEFAULTS: &'static str;

    type Config: Send + Sync + 'static;
    /// The app's own commands (`migrate`, management commands, `admin …`).
    type Command: clap::Subcommand + Send + 'static;

    /// Extracts and checks the app's section. `figment` already layers the defaults, the top-level
    /// `environment`, the config files and the environment variables.
    fn config(figment: Figment) -> anyhow::Result<Self::Config>;

    /// What both roles need, once per process: the database pool, migrations when
    /// `database.migrate_on_start`, start-up tasks. Safe to run in several processes at once.
    fn start(config: Self::Config) -> impl Future<Output = anyhow::Result<Self>> + Send;

    /// The HTTP listeners, until `shutdown` (then a graceful stop). No bus, no background work.
    fn serve(&self, shutdown: Shutdown) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// The bus (subscriptions, schedules) and any other background work, until `shutdown`. An app
    /// with nothing to consume returns `Ok(())` at once.
    fn consume(&self, shutdown: Shutdown) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Runs one of the app's commands. Connects on its own when it needs the database; never starts
    /// listeners.
    fn command(
        config: Self::Config,
        command: Self::Command,
    ) -> impl Future<Output = anyhow::Result<ExitCode>> + Send;
}

/// Fires [`Shutdown`] for every role of every app in the process.
#[derive(Debug)]
pub struct Trigger(watch::Sender<bool>);

impl Trigger {
    /// A trigger and the shutdown it fires.
    pub fn new() -> (Self, Shutdown) {
        let (tx, rx) = watch::channel(false);
        (Self(tx), Shutdown(rx))
    }

    /// Tells every role to stop.
    pub fn fire(&self) {
        self.0.send_replace(true);
    }
}

/// Resolves when the process stops (a signal, or another role failed). Clone it for each task.
#[derive(Debug, Clone)]
pub struct Shutdown(watch::Receiver<bool>);

impl Shutdown {
    /// Waits until the process stops (also when the [`Trigger`] is gone).
    pub async fn wait(mut self) {
        let _ = self.0.wait_for(|stop| *stop).await;
    }

    /// Whether the process is stopping.
    pub fn is_stopping(&self) -> bool {
        *self.0.borrow()
    }

    /// The underlying channel, for code that takes a `watch::Receiver<bool>` (e.g. `bus::Bus::run`).
    pub fn receiver(&self) -> watch::Receiver<bool> {
        self.0.clone()
    }

    /// A shutdown that never fires on its own (tests, one-off commands), with its trigger.
    pub fn manual() -> (Trigger, Self) {
        Trigger::new()
    }
}

/// Binds a TCP listener, naming the address in the error.
pub async fn bind(addr: &str) -> anyhow::Result<tokio::net::TcpListener> {
    use anyhow::Context as _;
    tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn firing_the_trigger_stops_every_clone() {
        let (trigger, shutdown) = Trigger::new();
        let a = tokio::spawn(shutdown.clone().wait());
        let b = tokio::spawn(shutdown.clone().wait());
        assert!(!shutdown.is_stopping());
        trigger.fire();
        a.await.unwrap();
        b.await.unwrap();
        assert!(shutdown.is_stopping());
    }

    #[tokio::test]
    async fn a_dropped_trigger_stops_too() {
        let (trigger, shutdown) = Trigger::new();
        drop(trigger);
        shutdown.wait().await;
    }
}
