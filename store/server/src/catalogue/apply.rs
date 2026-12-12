//! The catalogue as code (docs/20-store.md §3.2): `store/catalogue.json` in the repository, compiled into
//! the binary, is the source of truth for plans and products. [`apply`] makes the database match it:
//!
//! - plans in the file are created or updated (only when something differs); plans not in the file
//!   are hidden;
//! - products in the file get a new revision when their JSON changed (the same path as the admin
//!   editor: validated, grants described by their apps) and are put back on sale if archived;
//!   products not in the file are archived (off sale; past orders stay readable).
//!
//! Running it twice changes nothing the second time. `dry_run` reports what would change without
//! writing or calling apps. The deploy runs it after every store release
//! (`platform run store-api catalogue apply`).

use std::{collections::BTreeSet, fmt::Write as _};

use serde::Deserialize;
use serde_json::Value;

use super::{
    Validated,
    repo::{self, PlanInput, SaveError},
    validate,
};
use crate::{app::AppState, subscribers};

/// The repository's catalogue, compiled in.
pub const CATALOGUE: &str = include_str!("../../../catalogue.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    plans: Vec<PlanFile>,
    products: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    slug: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    cms_fragment: Option<String>,
    #[serde(default)]
    position: i32,
    #[serde(default = "yes")]
    visible: bool,
}

fn yes() -> bool {
    true
}

impl From<PlanFile> for PlanInput {
    fn from(p: PlanFile) -> Self {
        Self {
            slug: p.slug,
            name: p.name,
            description: p.description,
            cms_fragment: p.cms_fragment,
            position: p.position,
            visible: p.visible,
        }
    }
}

/// What [`apply`] did (or, dry, would do): one line per change or problem.
#[derive(Debug, Default)]
pub struct Report {
    pub lines: Vec<String>,
    /// A plan or product could not be applied (invalid, or its app is not answering).
    pub failed: bool,
}

impl Report {
    fn say(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    fn fail(&mut self, line: impl Into<String>) {
        self.failed = true;
        self.lines.push(line.into());
    }
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.lines.is_empty() {
            return f.write_str("catalogue: nothing to change");
        }
        let mut out = String::new();
        for l in &self.lines {
            let _ = writeln!(out, "{l}");
        }
        f.write_str(out.trim_end())
    }
}

fn same_plan(p: &repo::Plan, input: &PlanInput) -> bool {
    p.name == input.name.trim()
        && p.description == input.description.trim()
        && p.cms_fragment == input.cms_fragment
        && p.position == input.position
        && p.visible == input.visible
}

/// Applies `json` (the [`CATALOGUE`] format) to the database; see the module docs.
pub async fn apply(state: &AppState, json: &str, dry_run: bool) -> anyhow::Result<Report> {
    let file: File = serde_json::from_str(json)
        .map_err(|e| anyhow::anyhow!("the catalogue file is not valid: {e}"))?;
    let mut report = Report::default();
    if !dry_run {
        for (id, e) in subscribers::refresh(&state.db, &state.http, &state.config).await? {
            report.say(format!(
                "subscriber {id} is not answering ({e}); its products may fail"
            ));
        }
    }
    let config = &state.config;

    // Plans.
    let mut slugs = BTreeSet::new();
    for p in file.plans {
        let input = PlanInput::from(p);
        if !slugs.insert(input.slug.clone()) {
            report.fail(format!("plan {}: listed twice", input.slug));
            continue;
        }
        if let Some(e) = repo::check_plan(&input, config).into_iter().next() {
            report.fail(format!("plan {}: {e}", input.slug));
            continue;
        }
        let existing = repo::plan(&state.db, &input.slug).await?;
        if existing.as_ref().is_some_and(|p| same_plan(p, &input)) {
            continue;
        }
        let verb = if existing.is_some() {
            "updated"
        } else {
            "created"
        };
        if !dry_run {
            let mut tx = state.db.begin().await?;
            repo::save_plan(&mut tx, None, &input).await?;
            tx.commit().await?;
        }
        report.say(format!("plan {}: {verb}", input.slug));
    }
    for p in repo::plans(&state.db, true).await? {
        if p.visible && !slugs.contains(&p.slug) {
            if !dry_run {
                let mut tx = state.db.begin().await?;
                repo::save_plan(
                    &mut tx,
                    None,
                    &PlanInput {
                        slug: p.slug.clone(),
                        name: p.name.clone(),
                        description: p.description.clone(),
                        cms_fragment: p.cms_fragment.clone(),
                        position: p.position,
                        visible: false,
                    },
                )
                .await?;
                tx.commit().await?;
            }
            report.say(format!("plan {}: hidden (not in the catalogue)", p.slug));
        }
    }

    // Products.
    let registry = subscribers::Registry::load(&state.db).await?;
    let mut skus = BTreeSet::new();
    for p in file.products {
        let sku = p["sku"].as_str().unwrap_or("?").to_owned();
        if !skus.insert(sku.clone()) {
            report.fail(format!("product {sku}: listed twice"));
            continue;
        }
        let source = serde_json::to_string_pretty(&p)?;
        let v = match validate(&source, config, &registry) {
            Ok(v) => v,
            Err(errors) => {
                let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
                report.fail(format!("product {sku}: {}", errors.join("; ")));
                continue;
            }
        };
        let current = repo::product(&state.db, &v.sku).await?;
        let unchanged = current.as_ref().is_some_and(|c| {
            Validated::hash_of(&c.revision.source) == v.hash && c.plan_slug == v.plan
        });
        if !unchanged {
            if dry_run {
                report.say(format!(
                    "product {sku}: {}",
                    if current.is_some() {
                        "new revision"
                    } else {
                        "created"
                    }
                ));
            } else {
                match repo::save_product(&state.db, &state.http, config, None, &source).await {
                    Ok(s) if s.unchanged => {}
                    Ok(s) => report.say(format!("product {sku}: revision {}", s.n)),
                    Err(SaveError::Invalid(errors)) => {
                        let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
                        report.fail(format!("product {sku}: {}", errors.join("; ")));
                        continue;
                    }
                    Err(SaveError::Database(e)) => return Err(e.into()),
                }
            }
        }
        if current.as_ref().is_some_and(|c| c.archived) {
            if !dry_run {
                repo::set_archived(&state.db, None, &sku, false).await?;
            }
            report.say(format!("product {sku}: back on sale"));
        }
    }
    let on_sale = sqlx::query_scalar!("SELECT sku FROM products WHERE archived_at IS NULL")
        .fetch_all(&state.db)
        .await?;
    for sku in on_sale {
        if !skus.contains(&sku) {
            if !dry_run {
                repo::set_archived(&state.db, None, &sku, true).await?;
            }
            report.say(format!("product {sku}: archived (not in the catalogue)"));
        }
    }
    Ok(report)
}
