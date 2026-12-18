//! The apps compiled into this binary: their commands and how `serve` starts them. A new app adds a
//! feature, a variant and two match arms here (kit/docs/app-template.md §7).

use std::process::ExitCode;

use anyhow::bail;
use clap::Subcommand;

use crate::{config::Tree, serve};

/// Every app, compiled in or not (their sections are accepted in any configuration).
pub const ALL: [&str; 7] = [
    "identity",
    "tiles",
    "finexito",
    "cms",
    "store",
    "messaging",
    "bus",
];

/// The apps compiled into this binary, in start order.
pub fn compiled() -> Vec<&'static str> {
    let mut apps = Vec::new();
    if cfg!(feature = "identity") {
        apps.push("identity");
    }
    if cfg!(feature = "tiles") {
        apps.push("tiles");
    }
    if cfg!(feature = "finexito") {
        apps.push("finexito");
    }
    if cfg!(feature = "cms") {
        apps.push("cms");
    }
    if cfg!(feature = "store") {
        apps.push("store");
    }
    if cfg!(feature = "messaging") {
        apps.push("messaging");
    }
    if cfg!(feature = "bus") {
        apps.push("bus");
    }
    apps
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run apps: their HTTP listeners and their bus and background work, until SIGTERM or Ctrl-C.
    Serve(serve::Args),
    /// Load and validate the configuration of the named apps (every compiled-in app by default) without
    /// starting them; deploys run it before a restart.
    Check {
        /// Apps to check (default: every app compiled in).
        apps: Vec<String>,
    },
    /// Identity: sign-in, sessions, people and roles.
    #[cfg(feature = "identity")]
    #[command(subcommand)]
    Identity(identity::cli::Command),
    /// Tiles: Baldosa, the wall of rented tiles.
    #[cfg(feature = "tiles")]
    #[command(subcommand)]
    Tiles(tiles::cli::Command),
    /// Finexito: the task manager.
    #[cfg(feature = "finexito")]
    #[command(subcommand)]
    Finexito(finexito::cli::Command),
    /// The CMS: pages, posts and content other apps show.
    #[cfg(feature = "cms")]
    #[command(subcommand)]
    Cms(cms::cli::Command),
    /// The store and the coin wallet.
    #[cfg(feature = "store")]
    #[command(subcommand)]
    Store(store::cli::Command),
    /// Messaging: the inbox and email.
    #[cfg(feature = "messaging")]
    #[command(subcommand)]
    Messaging(messaging::cli::Command),
    /// The bus app: the one Bus admin section and the bus's upkeep.
    #[cfg(feature = "bus")]
    #[command(subcommand)]
    Bus(bus_app::cli::Command),
}

pub async fn run(tree: &Tree, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Serve(args) => serve::run(tree, args).await,
        Command::Check { apps } => check(tree, &apps),
        #[cfg(feature = "identity")]
        Command::Identity(c) => one::<identity::App>(tree, c).await,
        #[cfg(feature = "tiles")]
        Command::Tiles(c) => one::<tiles::App>(tree, c).await,
        #[cfg(feature = "finexito")]
        Command::Finexito(c) => one::<finexito::App>(tree, c).await,
        #[cfg(feature = "cms")]
        Command::Cms(c) => one::<cms::App>(tree, c).await,
        #[cfg(feature = "store")]
        Command::Store(c) => one::<store::App>(tree, c).await,
        #[cfg(feature = "messaging")]
        Command::Messaging(c) => one::<messaging::App>(tree, c).await,
        #[cfg(feature = "bus")]
        Command::Bus(c) => one::<bus_app::App>(tree, c).await,
    }
}

async fn one<A: kit::App>(tree: &Tree, command: A::Command) -> anyhow::Result<ExitCode> {
    A::command(tree.app::<A>()?, command).await
}

fn check(tree: &Tree, apps: &[String]) -> anyhow::Result<ExitCode> {
    let names: Vec<String> = if apps.is_empty() {
        compiled().into_iter().map(String::from).collect()
    } else {
        apps.to_vec()
    };
    for name in &names {
        check_one(name, tree)?;
        println!("{name}: configuration ok");
    }
    Ok(ExitCode::SUCCESS)
}

fn check_one(name: &str, tree: &Tree) -> anyhow::Result<()> {
    match name {
        #[cfg(feature = "identity")]
        "identity" => tree.app::<identity::App>().map(drop),
        #[cfg(feature = "tiles")]
        "tiles" => tree.app::<tiles::App>().map(drop),
        #[cfg(feature = "finexito")]
        "finexito" => tree.app::<finexito::App>().map(drop),
        #[cfg(feature = "cms")]
        "cms" => tree.app::<cms::App>().map(drop),
        #[cfg(feature = "store")]
        "store" => tree.app::<store::App>().map(drop),
        #[cfg(feature = "messaging")]
        "messaging" => tree.app::<messaging::App>().map(drop),
        #[cfg(feature = "bus")]
        "bus" => tree.app::<bus_app::App>().map(drop),
        other if ALL.contains(&other) => bail!("{other} is not compiled into this binary"),
        other => bail!("no app called {other:?} (apps: {})", ALL.join(", ")),
    }
}

/// Starts one app by name and spawns its roles.
pub async fn start(name: &str, tree: &Tree, ctx: &mut serve::Running) -> anyhow::Result<()> {
    match name {
        #[cfg(feature = "identity")]
        "identity" => ctx.start::<identity::App>(tree).await,
        #[cfg(feature = "tiles")]
        "tiles" => ctx.start::<tiles::App>(tree).await,
        #[cfg(feature = "finexito")]
        "finexito" => ctx.start::<finexito::App>(tree).await,
        #[cfg(feature = "cms")]
        "cms" => ctx.start::<cms::App>(tree).await,
        #[cfg(feature = "store")]
        "store" => ctx.start::<store::App>(tree).await,
        #[cfg(feature = "messaging")]
        "messaging" => ctx.start::<messaging::App>(tree).await,
        #[cfg(feature = "bus")]
        "bus" => ctx.start::<bus_app::App>(tree).await,
        other if ALL.contains(&other) => bail!("{other} is not compiled into this binary"),
        other => bail!("no app called {other:?} (apps: {})", ALL.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_apps_are_known_and_in_order() {
        let compiled = compiled();
        let order: Vec<_> = ALL
            .iter()
            .filter(|a| compiled.contains(a))
            .copied()
            .collect();
        assert_eq!(compiled, order);
    }
}
