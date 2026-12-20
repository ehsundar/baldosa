//! The configuration tree (kit/docs/app-template.md §4, ADR-0033).
//!
//! Lowest first: each app's compiled-in defaults, the top-level `environment`, each `--config` file in
//! order, then `BALDOSA_<KEY>__<KEY>…` environment variables. The top level holds what belongs to the
//! process (`environment`, `[log]`, `[serve]`); every other table is one app's section, which only that
//! app's crate reads and checks (`kit::App::config`).

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context, bail, ensure};
use figment::{
    Figment,
    providers::{Env, Format, Serialized, Toml},
    value::Value,
};
use serde::Deserialize;

use crate::apps;

/// Prefix of the environment variables that override the files.
pub const ENV_PREFIX: &str = "BALDOSA_";

/// Top-level keys that are not apps.
const PROCESS_KEYS: [&str; 3] = ["environment", "log", "serve"];

/// The process's own settings (the top level of the tree).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Process {
    /// `development` or `production`; passed to every app as its `environment`.
    pub environment: Option<String>,
    pub log: Log,
    pub serve: Serve,
}

impl Process {
    pub fn production(&self) -> bool {
        self.environment.as_deref() == Some("production")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    Pretty,
    Json,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Log {
    /// Defaults to `json` in production and `pretty` elsewhere.
    pub format: Option<LogFormat>,
    /// An `EnvFilter`; `RUST_LOG`, when set, wins.
    pub filter: String,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            format: None,
            filter: "info,sqlx=warn,tower_http=info".to_owned(),
        }
    }
}

/// What `baldosa serve` runs when the command line does not say.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Serve {
    /// Apps to run; empty = every app compiled in.
    pub apps: Vec<String>,
    /// The HTTP role (listeners).
    pub http: bool,
    /// The bus role (subscriptions, schedules, background work).
    pub bus: bool,
}

impl Default for Serve {
    fn default() -> Self {
        Self {
            apps: Vec::new(),
            http: true,
            bus: true,
        }
    }
}

/// The files and environment, layered; each app's section is read on demand.
pub struct Tree {
    figment: Figment,
    pub process: Process,
}

impl Tree {
    pub fn load(files: &[PathBuf]) -> anyhow::Result<Self> {
        let mut figment = Figment::new();
        for file in files {
            ensure!(
                file.is_file(),
                "config file {} does not exist",
                file.display()
            );
            figment = figment.merge(Toml::file_exact(file));
        }
        Self::from_figment(figment.merge(Env::prefixed(ENV_PREFIX).ignore(&["CONFIG"]).split("__")))
    }

    pub(crate) fn from_figment(figment: Figment) -> anyhow::Result<Self> {
        let top: BTreeMap<String, Value> =
            figment.extract().context("reading the configuration")?;
        for key in top.keys() {
            if !PROCESS_KEYS.contains(&key.as_str()) && !apps::ALL.contains(&key.as_str()) {
                bail!(
                    "unknown top-level key `{key}` in the configuration (expected {} or an app: {})",
                    PROCESS_KEYS.join(", "),
                    apps::ALL.join(", ")
                );
            }
        }
        let process: Process = figment
            .extract()
            .context("reading [log], [serve], environment")?;
        if let Some(env) = &process.environment {
            ensure!(
                env == "development" || env == "production",
                "environment must be development or production, not {env:?}"
            );
        }
        Ok(Self { figment, process })
    }

    /// One app's configuration: its defaults, the top-level `environment`, then its section.
    pub fn app<A: kit::App>(&self) -> anyhow::Result<A::Config> {
        let mut figment = Figment::from(Toml::string(A::DEFAULTS));
        if let Some(env) = &self.process.environment {
            figment = figment.merge(Serialized::default("environment", env));
        }
        figment = figment.merge(self.figment.clone().focus(A::NAME));
        A::config(figment).with_context(|| format!("the [{}] configuration", A::NAME))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(toml: &str) -> anyhow::Result<Tree> {
        Tree::from_figment(Figment::from(Toml::string(toml)))
    }

    #[test]
    fn an_empty_tree_is_development_with_both_roles() {
        let t = tree("").unwrap();
        assert!(!t.process.production());
        assert!(t.process.serve.http && t.process.serve.bus);
        assert!(t.process.serve.apps.is_empty());
    }

    #[test]
    fn unknown_top_level_keys_are_refused() {
        let err = tree("[shop]\nx = 1").err().unwrap();
        assert!(format!("{err:#}").contains("unknown top-level key `shop`"));
        assert!(tree("environment = \"staging\"").is_err());
        assert!(tree("[log]\ncolour = true").is_err());
    }

    #[test]
    fn app_sections_and_process_keys_are_accepted() {
        let t = tree(
            "environment = \"production\"\n[log]\nformat = \"json\"\n[serve]\napps = [\"store\"]\n\
             [store]\nx = 1\n[tiles.server]\nbind = \"127.0.0.1:1\"",
        )
        .unwrap();
        assert!(t.process.production());
        assert_eq!(t.process.log.format, Some(LogFormat::Json));
        assert_eq!(t.process.serve.apps, ["store"]);
    }

    #[test]
    fn later_files_win_and_the_environment_wins_over_files() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.toml");
        let b = dir.path().join("b.toml");
        std::fs::write(&a, "[serve]\napps = [\"cms\"]\nhttp = false").unwrap();
        std::fs::write(&b, "[serve]\napps = [\"store\"]").unwrap();
        let t = Tree::load(&[a.clone(), b]).unwrap();
        assert_eq!(t.process.serve.apps, ["store"]);
        assert!(!t.process.serve.http);
        let missing = dir.path().join("missing.toml");
        assert!(Tree::load(&[a, missing]).is_err());
    }
}
