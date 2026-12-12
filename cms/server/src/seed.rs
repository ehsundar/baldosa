//! Showcase content (`cms seed`): the files in `seed/<space>/<path>.md`, compiled in.
//!
//! A file is TOML front matter between `+++` lines (`kind`, `title`, `summary`) and a body. The body
//! is Markdown, except fenced blocks opened with ```` ```bui ```` (one BUI component as JSON) and
//! ```` ```fragment ```` (a fragment path), which become blocks of their own. `{{origin}}` is replaced
//! by the configured public origin. Each page is created and published; existing pages are left alone
//! unless `overwrite`, which writes the draft and publishes it again.

use std::fmt;

use anyhow::{Context, bail};
use serde::Deserialize;
use sqlx::PgPool;

use crate::{
    config::Config,
    content::{Block, Kind, check_block, check_meta, check_path, repo},
};

/// `(space, path, file)` of every seed page. Fragments come first so pages that include them render.
pub const SEED: [(&str, &str, &str); 14] = [
    (
        "baldosa",
        "blocks/about-coins",
        include_str!("../seed/baldosa/blocks/about-coins.md"),
    ),
    (
        "baldosa",
        "blocks/listing-tips",
        include_str!("../seed/baldosa/blocks/listing-tips.md"),
    ),
    (
        "baldosa",
        "blocks/report-policy",
        include_str!("../seed/baldosa/blocks/report-policy.md"),
    ),
    (
        "baldosa",
        "blocks/sign-in-intro",
        include_str!("../seed/baldosa/blocks/sign-in-intro.md"),
    ),
    (
        "baldosa",
        "blocks/why-a-tile",
        include_str!("../seed/baldosa/blocks/why-a-tile.md"),
    ),
    (
        "baldosa",
        "listing/features",
        include_str!("../seed/baldosa/listing/features.md"),
    ),
    (
        "finexito",
        "blocks/quick-add-tip",
        include_str!("../seed/finexito/blocks/quick-add-tip.md"),
    ),
    (
        "finexito",
        "help/quick-add",
        include_str!("../seed/finexito/help/quick-add.md"),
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
    let (front, body) = rest
        .split_once("\n+++\n")
        .context("front matter ends with +++")?;
    let front: Front = toml::from_str(front).context("front matter")?;
    let kind = Kind::parse(&front.kind).context("kind is page, post or fragment")?;

    let mut blocks = Vec::new();
    let mut markdown = String::new();
    let mut fence: Option<(&str, String)> = None;
    let flush = |md: &mut String, blocks: &mut Vec<Block>| {
        if !md.trim().is_empty() {
            blocks.push(Block::Markdown {
                text: md.trim().to_owned(),
            });
        }
        md.clear();
    };
    for line in body.lines() {
        match &mut fence {
            Some((kind, buf)) => {
                if line.trim_end() == "```" {
                    let block = if *kind == "bui" {
                        Block::Bui {
                            component: serde_json::from_str(buf).context("a ```bui block")?,
                        }
                    } else {
                        Block::Fragment {
                            path: buf.trim().to_owned(),
                        }
                    };
                    blocks.push(block);
                    fence = None;
                } else {
                    buf.push_str(line);
                    buf.push('\n');
                }
            }
            None => match line.trim_end() {
                "```bui" | "```fragment" => {
                    flush(&mut markdown, &mut blocks);
                    let kind = if line.trim_end() == "```bui" {
                        "bui"
                    } else {
                        "fragment"
                    };
                    fence = Some((kind, String::new()));
                }
                _ => {
                    markdown.push_str(line);
                    markdown.push('\n');
                }
            },
        }
    }
    if fence.is_some() {
        bail!("an unclosed ```bui or ```fragment block");
    }
    flush(&mut markdown, &mut blocks);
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
    fn fences_become_blocks() {
        let page = parse(
            "+++\nkind = \"page\"\ntitle = \"T\"\n+++\nIntro\n\n```bui\n{\"type\": \"divider\"}\n```\n\n```fragment\nblocks/x\n```\n\n```\ncode stays\n```\n",
            "https://ehsandar.dev",
        )
        .unwrap();
        let types: Vec<_> = page.blocks.iter().map(Block::type_name).collect();
        assert_eq!(types, ["markdown", "bui", "fragment", "markdown"]);
        assert!(parse("no front matter", "x").is_err());
        assert!(parse("+++\nkind = \"x\"\ntitle = \"T\"\n+++\n", "x").is_err());
    }
}
