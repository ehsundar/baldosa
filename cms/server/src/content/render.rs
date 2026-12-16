//! Blocks → BUI. Pure apart from [`includes`], which loads the fragments a page includes, so the
//! rest is unit-tested without a database.

use std::collections::BTreeMap;

use bui::{
    DateStyle, DisplayValue, Icon, Key, Presentation, Screen, TextStyle, TextTone, build::*,
};
use sqlx::PgPool;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use bui_server::markdown;

use super::{Block, Kind, Space, nothing_here, repo};
use crate::config::Config;

/// Published fragments by path.
pub type Includes = BTreeMap<String, Vec<Block>>;

/// The invalidation key of one page (its screens refresh when an editor changes it).
pub fn page_key(id: Uuid) -> Key {
    Key(format!("page:{id}"))
}

/// Loads the published fragments `blocks` include (same space, one level).
pub async fn includes(db: &PgPool, space: &str, blocks: &[Block]) -> Result<Includes, sqlx::Error> {
    let paths: Vec<String> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Fragment { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    if paths.is_empty() {
        return Ok(Includes::new());
    }
    Ok(repo::published_fragments(db, space, &paths)
        .await?
        .into_iter()
        .collect())
}

fn block_components(
    config: &Config,
    block: &Block,
    includes: Option<&Includes>,
) -> Vec<bui::Component> {
    match block {
        Block::Markdown { text } => markdown::to_components(text, config.public_host()),
        Block::Bui { component } => vec![(**component).clone()],
        Block::Fragment { path } => includes
            .and_then(|i| i.get(path))
            .map(|blocks| {
                blocks
                    .iter()
                    .flat_map(|b| block_components(config, b, None))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The components of a page's blocks. Fragments not published (or included from a fragment) are
/// skipped.
pub fn body(config: &Config, blocks: &[Block], includes: &Includes) -> Vec<bui::Component> {
    blocks
        .iter()
        .flat_map(|b| block_components(config, b, Some(includes)))
        .collect()
}

pub fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

/// Everything a page screen shows.
pub struct PageView<'a> {
    pub space: &'a Space,
    pub path: &'a str,
    /// The route the client asked for (the host's, for a mounted space).
    pub route: String,
    pub presentation: Presentation,
    pub page_id: Uuid,
    pub kind: Kind,
    pub title: &'a str,
    pub summary: &'a str,
    pub blocks: &'a [Block],
    pub first_published_at: Option<OffsetDateTime>,
    /// A notice above the content (admin previews).
    pub notice: Option<String>,
    /// Admin previews have no share button.
    pub shareable: bool,
}

/// A page, post or fragment as a screen. Posts show their summary and date first.
pub fn page_screen(config: &Config, v: &PageView<'_>, includes: &Includes) -> Screen {
    let id = match v.kind {
        Kind::Page => "cms_page",
        Kind::Post => "cms_post",
        Kind::Fragment => "cms_fragment",
    };
    let mut items = Vec::new();
    if let Some(n) = &v.notice {
        items.push(banner(bui::Tone::Info, n.clone()).into());
    }
    if v.kind == Kind::Post {
        if !v.summary.is_empty() {
            items.push(
                text(v.summary)
                    .style(TextStyle::Callout)
                    .tone(TextTone::Secondary)
                    .into(),
            );
        }
        if let Some(at) = v.first_published_at {
            items.push(
                key_value([(
                    "Published".to_owned(),
                    DisplayValue::datetime(rfc3339(at), DateStyle::Date),
                )])
                .into(),
            );
        }
    }
    let content = body_or_placeholder(body(config, v.blocks, includes));
    items.extend(content);
    let mut screen = Screen::push(id, v.route.clone())
        .presentation(v.presentation)
        .title(v.title)
        .refresh_on([page_key(v.page_id)])
        .body(items);
    if v.shareable && v.kind != Kind::Fragment {
        screen = screen.toolbar(ui![icon_button(
            Icon::Share,
            "Share",
            bui::Action::share(v.space.url_of(config, v.path), Some(v.title.to_owned()))
        )]);
    }
    screen
}

fn body_or_placeholder(components: Vec<bui::Component>) -> Vec<bui::Component> {
    if components.is_empty() {
        vec![nothing_here()]
    } else {
        components
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::defaults().unwrap()
    }

    fn space() -> Space {
        Space {
            id: "baldosa".into(),
            name: "Baldosa".into(),
            description: String::new(),
            base_path: "/baldosa".into(),
            mounted: true,
        }
    }

    #[test]
    fn fragments_are_included_one_level_deep() {
        let c = config();
        let blocks = vec![
            Block::Markdown {
                text: "Before".into(),
            },
            Block::Fragment {
                path: "blocks/tips".into(),
            },
            Block::Fragment {
                path: "blocks/missing".into(),
            },
        ];
        let mut inc = Includes::new();
        inc.insert(
            "blocks/tips".into(),
            vec![
                Block::Markdown { text: "Tip".into() },
                Block::Fragment {
                    path: "blocks/deeper".into(),
                },
            ],
        );
        let out = serde_json::to_value(body(&c, &blocks, &inc)).unwrap();
        assert_eq!(out.as_array().unwrap().len(), 2);
        assert_eq!(out[1]["spans"][0]["text"], "Tip");
    }

    #[test]
    fn post_screens_validate_and_can_be_shared() {
        let c = config();
        let s = space();
        let blocks = vec![Block::Markdown {
            text: "# Hello\n\nWorld".into(),
        }];
        let v = PageView {
            space: &s,
            path: "listing/features",
            route: "/pages/listing/features".into(),
            presentation: Presentation::Push,
            page_id: Uuid::nil(),
            kind: Kind::Post,
            title: "Features",
            summary: "What you get",
            blocks: &blocks,
            first_published_at: Some(OffsetDateTime::UNIX_EPOCH),
            notice: None,
            shareable: true,
        };
        let screen = page_screen(&c, &v, &Includes::new());
        screen.validate(&super::super::policy(&c)).unwrap();
        let json = serde_json::to_value(&screen).unwrap();
        assert_eq!(json["route"], "/pages/listing/features");
        assert_eq!(
            json["toolbar"][0]["action"]["url"],
            "https://ehsandar.dev/baldosa/pages/listing/features"
        );
        assert_eq!(json["refresh"]["keys"][0], format!("page:{}", Uuid::nil()));
        let empty = PageView {
            blocks: &[],
            kind: Kind::Fragment,
            ..v
        };
        let json = serde_json::to_value(page_screen(&c, &empty, &Includes::new())).unwrap();
        assert_eq!(json["body"][0]["type"], "empty_state");
        assert!(json.get("toolbar").is_none());
    }
}
