//! `baldosa`: every server app of ehsandar.dev in one binary (ADR-0033, kit/docs/app-template.md).
//!
//! ```text
//! baldosa [--config FILE]… serve [APP]… [--http] [--bus]   run apps (every app compiled in by default)
//! baldosa [--config FILE]… check [APP]…                     validate the configuration of the apps
//!                                                          serve would run (or those named), start nothing
//! baldosa [--config FILE]… <app> <command>…                 one of an app's commands
//! ```
//!
//! This crate only routes: it loads the configuration tree (`config`), sets up logging (`logging`),
//! handles signals and runs apps (`serve`). Each app's commands live in that app's crate (`<app>::cli`).

mod apps;
mod config;
mod logging;
mod serve;

use std::{path::PathBuf, process::ExitCode};

use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "baldosa",
    version,
    about = "Every ehsandar.dev server app in one binary",
    propagate_version = true
)]
struct Cli {
    /// Configuration files over the apps' compiled-in defaults, later wins (repeat it; or BALDOSA_CONFIG,
    /// paths separated by `:`). Environment variables BALDOSA_<KEY>__<KEY>… win over every file.
    #[arg(
        long = "config",
        short = 'c',
        global = true,
        env = "BALDOSA_CONFIG",
        value_delimiter = ':',
        value_name = "FILE"
    )]
    config: Vec<PathBuf>,

    #[command(subcommand)]
    command: apps::Command,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("error: starting the runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(run(cli))
}

async fn run(cli: Cli) -> ExitCode {
    let tree = match config::Tree::load(&cli.config) {
        Ok(tree) => tree,
        Err(err) => {
            eprintln!("error: {err:#}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = logging::init(&tree.process) {
        eprintln!("error: logging: {err:#}");
        return ExitCode::FAILURE;
    }
    match apps::run(&tree, cli.command).await {
        Ok(code) => code,
        Err(err) => {
            tracing::error!(error = format!("{err:#}"), "failed");
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn config_files_repeat_and_split_on_colons() {
        let cli = Cli::try_parse_from([
            "baldosa",
            "--config",
            "a.toml:b.toml",
            "-c",
            "c.toml",
            "serve",
        ])
        .unwrap();
        assert_eq!(
            cli.config,
            ["a.toml", "b.toml", "c.toml"].map(PathBuf::from)
        );
    }
}
