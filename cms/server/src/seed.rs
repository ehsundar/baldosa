//! Showcase content (`cms seed`): the files in `seed/<space>/<path>.md`, compiled in.
//!
//! A file is TOML front matter between `+++` lines (`kind`, `title`, `summary`) and a body. The body
//! is the text of a page as the editor writes it (`crate::content::body`): Markdown, and fences for the other
//! blocks (```` ```bui ```` with one BUI component as JSON, ```` ```fragment ```` with a path). `{{origin}}` is replaced
//! by the configured public origin. Each page is created and published; existing pages are left alone
//! unless `overwrite`, which writes the draft and publishes it again.
//!
//! It also creates the first wording of every message (messaging/docs/messaging.md §5): a `messaging.copy`
//! document per file in `messaging/server/copy/<template id>.md`, named `message:<template id>`
//! (`external_ref`) and owned by nobody. Such a file is front matter only, one TOML string per field.
//! An existing document is left alone unless `overwrite`, which saves the file's fields as its next
//! version (Messaging receives it as a new revision).

use std::fmt;

use anyhow::{Context, bail};
use serde::Deserialize;
use sqlx::PgPool;

use bui::{FormValue, Params};

use crate::{
    app::AppState,
    config::Config,
    content::{Block, Kind, body, check_block, check_meta, check_path, repo},
    documents::{
        actions::{self as doc_actions, Actor},
        repo as doc_repo,
    },
};

/// The CMS template of message wording, and the prefix of its documents' `external_ref`.
pub const COPY_TEMPLATE: &str = "messaging.copy";
pub const COPY_REF_PREFIX: &str = "message:";

/// `(message template id, file)` of every message's first wording, from Messaging's directory.
pub const COPY: [(&str, &str); 19] = [
    (
        "identity.sign-in-link",
        include_str!("../../../messaging/server/copy/identity.sign-in-link.md"),
    ),
    (
        "mosaic.notice",
        include_str!("../../../messaging/server/copy/mosaic.notice.md"),
    ),
    (
        "platform.contact-answer",
        include_str!("../../../messaging/server/copy/platform.contact-answer.md"),
    ),
    (
        "platform.contact-copy",
        include_str!("../../../messaging/server/copy/platform.contact-copy.md"),
    ),
    (
        "platform.contact-received",
        include_str!("../../../messaging/server/copy/platform.contact-received.md"),
    ),
    (
        "platform.invitation",
        include_str!("../../../messaging/server/copy/platform.invitation.md"),
    ),
    (
        "platform.news",
        include_str!("../../../messaging/server/copy/platform.news.md"),
    ),
    (
        "platform.notice",
        include_str!("../../../messaging/server/copy/platform.notice.md"),
    ),
    (
        "store.coins-asked",
        include_str!("../../../messaging/server/copy/store.coins-asked.md"),
    ),
    (
        "store.coins-declined",
        include_str!("../../../messaging/server/copy/store.coins-declined.md"),
    ),
    (
        "store.coins-given",
        include_str!("../../../messaging/server/copy/store.coins-given.md"),
    ),
    (
        "store.receipt",
        include_str!("../../../messaging/server/copy/store.receipt.md"),
    ),
    (
        "tiles.comes-down",
        include_str!("../../../messaging/server/copy/tiles.comes-down.md"),
    ),
    (
        "tiles.comes-down-no-coins",
        include_str!("../../../messaging/server/copy/tiles.comes-down-no-coins.md"),
    ),
    (
        "tiles.first-up",
        include_str!("../../../messaging/server/copy/tiles.first-up.md"),
    ),
    (
        "tiles.picture-back",
        include_str!("../../../messaging/server/copy/tiles.picture-back.md"),
    ),
    (
        "tiles.picture-hidden",
        include_str!("../../../messaging/server/copy/tiles.picture-hidden.md"),
    ),
    (
        "tiles.rental-expiring",
        include_str!("../../../messaging/server/copy/tiles.rental-expiring.md"),
    ),
    (
        "tiles.reported",
        include_str!("../../../messaging/server/copy/tiles.reported.md"),
    ),
];

/// A wording file's fields as form values (see the module docs).
pub fn copy_params(file: &str) -> anyhow::Result<Params> {
    let rest = file
        .strip_prefix("+++\n")
        .context("a wording file starts with +++")?;
    let (front, body) = rest
        .split_once("\n+++")
        .context("front matter ends with +++")?;
    if !body.trim().is_empty() {
        bail!("a wording file is front matter only");
    }
    let table: toml::Table = toml::from_str(front).context("front matter")?;
    let mut params = Params::new();
    for (k, v) in table {
        let toml::Value::String(s) = v else {
            bail!("{k}: every field is a string");
        };
        params.insert(k, FormValue::Text(s));
    }
    Ok(params)
}

/// `(space, path, file)` of every seed page. Fragments come first so pages that include them render.
pub const SEED: [(&str, &str, &str); 18] = [
    (
        "tiles",
        "blocks/about-coins",
        include_str!("../seed/tiles/blocks/about-coins.md"),
    ),
    (
        "tiles",
        "blocks/listing-tips",
        include_str!("../seed/tiles/blocks/listing-tips.md"),
    ),
    (
        "tiles",
        "blocks/welcome",
        include_str!("../seed/tiles/blocks/welcome.md"),
    ),
    (
        "tiles",
        "blocks/report-policy",
        include_str!("../seed/tiles/blocks/report-policy.md"),
    ),
    (
        "tiles",
        "blocks/signing-in",
        include_str!("../seed/tiles/blocks/signing-in.md"),
    ),
    (
        "tiles",
        "blocks/why-a-tile",
        include_str!("../seed/tiles/blocks/why-a-tile.md"),
    ),
    ("tiles", "help", include_str!("../seed/tiles/help.md")),
    (
        "tiles",
        "help/home-screen",
        include_str!("../seed/tiles/help/home-screen.md"),
    ),
    (
        "tiles",
        "help/rules",
        include_str!("../seed/tiles/help/rules.md"),
    ),
    (
        "tiles",
        "listing/features",
        include_str!("../seed/tiles/listing/features.md"),
    ),
    (
        "todos",
        "blocks/quick-add-tip",
        include_str!("../seed/todos/blocks/quick-add-tip.md"),
    ),
    (
        "todos",
        "help/quick-add",
        include_str!("../seed/todos/help/quick-add.md"),
    ),
    ("site", "home", include_str!("../seed/site/home.md")),
    ("site", "about", include_str!("../seed/site/about.md")),
    (
        "site",
        "blog/hello-world",
        include_str!("../seed/site/blog/hello-world.md"),
    ),
    (
        "site",
        "blog/content-everywhere",
        include_str!("../seed/site/blog/content-everywhere.md"),
    ),
    (
        "site",
        "blog/one-sign-in",
        include_str!("../seed/site/blog/one-sign-in.md"),
    ),
    (
        "site",
        "blog/drawn-natively",
        include_str!("../seed/site/blog/drawn-natively.md"),
    ),
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Front {
    kind: String,
    title: String,
    #[serde(default)]
    summary: String,
}

/// One parsed seed page.
#[derive(Debug)]
pub struct SeedPage {
    pub kind: Kind,
    pub title: String,
    pub summary: String,
    pub blocks: Vec<Block>,
}

/// Parses a seed file (see the module docs).
pub fn parse(file: &str, origin: &str) -> anyhow::Result<SeedPage> {
    let file = file.replace("{{origin}}", origin);
    let rest = file
        .strip_prefix("+++\n")
        .context("a seed file starts with +++")?;
    let (front, text) = rest
        .split_once("\n+++\n")
        .context("front matter ends with +++")?;
    let front: Front = toml::from_str(front).context("front matter")?;
    let kind = Kind::parse(&front.kind).context("kind is page, post or fragment")?;

    let blocks = body::parse(text).map_err(anyhow::Error::msg)?;
    Ok(SeedPage {
        kind,
        title: front.title,
        summary: front.summary,
        blocks,
    })
}

/// Parses and checks a seed page like an editor's input.
pub fn checked(config: &Config, space: &str, path: &str, file: &str) -> anyhow::Result<SeedPage> {
    let page = parse(file, &config.public_origin).with_context(|| format!("{space}/{path}"))?;
    let limits = &config.limits.content;
    if !(space == crate::content::SITE && path == "home") {
        check_path(limits, space, path)
            .map_err(|r| anyhow::anyhow!("{space}/{path}: {}", r.message))?;
    }
    check_meta(limits, &page.title, &page.summary)
        .map_err(|r| anyhow::anyhow!("{space}/{path}: {}", r.message))?;
    for b in &page.blocks {
        check_block(config, space, b)
            .map_err(|r| anyhow::anyhow!("{space}/{path}: {}: {}", r.field, r.message))?;
    }
    Ok(page)
}

/// What a seed run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "seed: {} created, {} updated, {} left as they were",
            self.created, self.updated, self.skipped
        )
    }
}

/// Creates (or, with `overwrite`, saves again) every message's wording (see the module docs).
pub async fn copies(state: &AppState, overwrite: bool) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let t = state
        .templates
        .get(COPY_TEMPLATE)
        .context("the messaging.copy template")?;
    for (template, file) in COPY {
        let params = copy_params(file).with_context(|| format!("copy/{template}.md"))?;
        let external_ref = format!("{COPY_REF_PREFIX}{template}");
        let failed = |e: doc_actions::WriteError| anyhow::anyhow!("copy/{template}.md: {e:?}");
        match doc_repo::by_ref(&state.db, &t.id, &external_ref).await? {
            Some(_) if !overwrite => report.skipped += 1,
            Some(id) => {
                doc_actions::save(state, id, Actor::App(&t.space), None, &params)
                    .await
                    .map_err(failed)?;
                report.updated += 1;
            }
            None => {
                doc_actions::create(state, t, None, Some(&external_ref), &params)
                    .await
                    .map_err(failed)?;
                report.created += 1;
            }
        }
    }
    Ok(report)
}

/// Loads every seed page (see the module docs).
pub async fn run(db: &PgPool, config: &Config, overwrite: bool) -> anyhow::Result<Report> {
    let mut report = Report::default();
    for (space, path, file) in SEED {
        let page = checked(config, space, path, file)?;
        let mut tx = db.begin().await?;
        let existing = sqlx::query_scalar!(
            "SELECT id FROM pages WHERE space_id = $1 AND path = $2 FOR UPDATE",
            space,
            path
        )
        .fetch_optional(&mut *tx)
        .await?;
        let id = match existing {
            Some(_) if !overwrite => {
                report.skipped += 1;
                continue;
            }
            Some(id) => {
                sqlx::query!(
                    "UPDATE pages SET kind = $2, title = $3, summary = $4, blocks = $5,
                            version = version + 1, updated_at = now()
                      WHERE id = $1",
                    id,
                    page.kind.as_str(),
                    page.title,
                    page.summary,
                    sqlx::types::Json(&page.blocks) as _,
                )
                .execute(&mut *tx)
                .await?;
                report.updated += 1;
                id
            }
            None => {
                report.created += 1;
                repo::create_page(
                    &mut tx,
                    &repo::NewPage {
                        space,
                        path,
                        kind: page.kind.as_str(),
                        title: &page.title,
                        summary: &page.summary,
                        blocks: &page.blocks,
                        by: None,
                    },
                )
                .await?
            }
        };
        let version = repo::lock(&mut tx, id)
            .await?
            .context("page vanished")?
            .version;
        repo::publish(&mut tx, id, version, None).await?;
        repo::audit(
            &mut tx,
            None,
            "seed",
            Some(id),
            &format!("Seeded {space}/{path}"),
        )
        .await?;
        tx.commit().await?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_seed_page_is_valid_content() {
        let config = Config::defaults().unwrap();
        for (space, path, file) in SEED {
            let page = checked(&config, space, path, file).unwrap();
            assert!(!page.blocks.is_empty(), "{space}/{path}");
        }
    }

    #[test]
    fn every_seed_file_is_listed() {
        fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else if path.extension().is_some_and(|e| e == "md") {
                    let rel = path.strip_prefix(root).unwrap().with_extension("");
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("seed");
        let mut on_disk = Vec::new();
        walk(&root, &root, &mut on_disk);
        on_disk.sort();
        let mut listed: Vec<String> = SEED.iter().map(|(s, p, _)| format!("{s}/{p}")).collect();
        listed.sort();
        assert_eq!(listed, on_disk, "add every file under seed/ to SEED");
    }

    #[test]
    fn every_wording_file_is_listed_and_valid() {
        let config = Config::defaults().unwrap();
        let templates = crate::templates::Templates::load(&config.limits.documents).unwrap();
        let t = templates.get(COPY_TEMPLATE).unwrap();
        for (template, file) in COPY {
            let params = copy_params(file).unwrap();
            crate::templates::validate::check(t, &params, &config.limits.documents)
                .unwrap_or_else(|p| panic!("{template}: {p:?}"));
        }
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../messaging/server/copy");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                e.file_name()
                    .to_string_lossy()
                    .strip_suffix(".md")
                    .map(str::to_owned)
            })
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = COPY.iter().map(|(t, _)| (*t).to_owned()).collect();
        listed.sort();
        assert_eq!(
            listed, on_disk,
            "add every file of messaging/server/copy to COPY"
        );
        assert!(copy_params("+++\nx = 1\n+++\n").is_err());
        assert!(copy_params("+++\nx = \"a\"\n+++\nbody\n").is_err());
    }

    #[test]
    fn fences_become_blocks() {
        let page = parse(
            "+++\nkind = \"page\"\ntitle = \"T\"\n+++\nIntro\n\n```bui\n{\"type\": \"divider\"}\n```\n\n```fragment\nblocks/x\n```\n\n```\ncode stays\n```\n",
            "https://baldosa.app",
        )
        .unwrap();
        let types: Vec<_> = page.blocks.iter().map(Block::type_name).collect();
        assert_eq!(types, ["markdown", "bui", "fragment", "markdown"]);
        assert!(parse("no front matter", "x").is_err());
        assert!(parse("+++\nkind = \"x\"\ntitle = \"T\"\n+++\n", "x").is_err());
    }
}
