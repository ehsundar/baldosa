//! Content: spaces, pages and their blocks (cms/docs/cms.md §3).
//!
//! A page's body is a list of [`Block`]s stored as JSON. Clients never see blocks: [`render`] turns
//! them into BUI components (Markdown by `bui_server::markdown`, on the server; ADR-0008).

pub mod events;
pub mod render;
pub mod repo;
pub mod screens;

use bui::{Component, Policy, Screen, build::*};
use serde::{Deserialize, Serialize};

use crate::config::{Config, ContentLimits};

/// The space whose content the CMS shows at its own root and on the blog.
pub const SITE: &str = "site";

/// First path segments of the `site` space that are the CMS's own routes. `blog` itself is the post
/// list, so a `site` path may be `blog/<slug>` but not `blog`.
pub const RESERVED: [&str; 3] = ["admin", "mounts", "spaces"];

/// What a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A screen of its own.
    Page,
    /// A dated page, listed on the blog (space `site`).
    Post,
    /// A piece for embedding (`embed`) or including (a `fragment` block).
    Fragment,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Page, Self::Post, Self::Fragment];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Post => "post",
            Self::Fragment => "fragment",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Page => "Page",
            Self::Post => "Post",
            Self::Fragment => "Fragment",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// Who may read a published page (cms/docs/shared-pages-and-print.md §1). A live setting of the page,
/// not part of its draft or revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Anyone.
    Public,
    /// Editors and the people it is shared with; never listed.
    Restricted,
}

impl Visibility {
    pub const ALL: [Self; 2] = [Self::Public, Self::Restricted];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Restricted => "restricted",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Public => "Everyone",
            Self::Restricted => "Only people I share with",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
}

/// How a page prints (cms/docs/shared-pages-and-print.md §2.1). Part of the content: drafted,
/// published and restored with the blocks. The default prints as any web page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
    /// Prints as a document on this paper, with a Print button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<bui::Paper>,
    /// `paper` shows the page on screen as the printed sheet.
    pub look: bui::DocumentLook,
    /// The name offered for a saved PDF; the title when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

impl Layout {
    /// The BUI `document` of a page with this layout and `title`; `None` unless it prints.
    pub fn document(&self, title: &str) -> Option<bui::Document> {
        self.print.map(|paper| bui::Document {
            paper,
            look: self.look,
            file_name: Some(self.file_name.clone().unwrap_or_else(|| title.to_owned())),
        })
    }
}

/// Checks a layout before it is stored.
pub fn check_layout(limits: &ContentLimits, layout: &Layout) -> Result<(), Refusal> {
    if let Some(name) = &layout.file_name {
        let max = limits.file_name_chars.min(bui::MAX_FILE_NAME_CHARS);
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return Err(refuse("file_name", "Use plain text, or leave it empty."));
        }
        if name.chars().count() > max {
            return Err(refuse(
                "file_name",
                format!("Use at most {max} characters."),
            ));
        }
    }
    Ok(())
}

/// One block of a page's body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    /// CommonMark: headings, paragraphs with bold, italic and links, lists, quotes, code, images
    /// (`https` only) and rules. Raw HTML is dropped.
    Markdown { text: String },
    /// One BUI component, shown as it is (cards, buttons, banners, embeds…). No forms or inputs.
    Bui { component: Box<Component> },
    /// The published blocks of a fragment of the same space, included in place (one level).
    Fragment { path: String },
    /// A role, a school or a project of a résumé: who and where on the left, when on the right, then
    /// Markdown (bullets). Dates are free text ("2021", "Mar 2024", "now").
    Entry(Entry),
    /// A row of short items (skills), with an optional label before them.
    Tags {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        label: String,
        items: Vec<String>,
    },
}

/// An `entry` block's fields; only `title` is required.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Entry {
    /// The role, degree or project.
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub org: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub place: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub start: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub end: String,
    /// Markdown.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
}

impl Entry {
    /// `start – end`, either alone, or empty.
    pub fn dates(&self) -> String {
        match (self.start.trim(), self.end.trim()) {
            ("", "") => String::new(),
            (s, "") => s.to_owned(),
            ("", e) => e.to_owned(),
            (s, e) => format!("{s} – {e}"),
        }
    }
}

impl Block {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Markdown { .. } => "markdown",
            Self::Bui { .. } => "bui",
            Self::Fragment { .. } => "fragment",
            Self::Entry(_) => "entry",
            Self::Tags { .. } => "tags",
        }
    }
}

/// A space: where its content is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The web path of the app that shows it (`/c`, `/baldosa`).
    pub base_path: String,
    /// Shown inside its app under `/pages/…` through the gateway mount.
    pub mounted: bool,
}

impl Space {
    /// The route of a page in the app that shows it: `/pages/{path}` in a mounted space, `/{path}`
    /// in the CMS's own `site`.
    pub fn route_of(&self, path: &str) -> String {
        if self.mounted {
            format!("/pages/{path}")
        } else {
            format!("/{path}")
        }
    }

    /// The public web address of a page (share links).
    pub fn url_of(&self, config: &Config, path: &str) -> String {
        format!(
            "{}{}{}",
            config.public_origin,
            self.base_path,
            self.route_of(path)
        )
    }
}

/// Why a piece of content was refused, for the field it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub field: &'static str,
    pub message: String,
}

fn refuse(field: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        field,
        message: message.into(),
    }
}

/// Checks a page path: lower-case words joined by `-`, segments by `/`, within the caps; in `site`
/// its first segment must not be one of the CMS's own routes.
pub fn check_path(limits: &ContentLimits, space: &str, path: &str) -> Result<(), Refusal> {
    let word_ok = |seg: &str| {
        !seg.is_empty()
            && seg.split('-').all(|w| {
                !w.is_empty()
                    && w.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
    };
    if path.is_empty() {
        return Err(refuse("path", "Give the page a path."));
    }
    if path.chars().count() > limits.path_chars {
        return Err(refuse(
            "path",
            format!("Use at most {} characters.", limits.path_chars),
        ));
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() > limits.path_segments {
        return Err(refuse(
            "path",
            format!("Use at most {} segments.", limits.path_segments),
        ));
    }
    if !segments.iter().all(|s| word_ok(s)) {
        return Err(refuse(
            "path",
            "Use lower-case letters and digits, words joined by - and segments by /.",
        ));
    }
    if space == SITE && path == "blog" {
        return Err(refuse(
            "path",
            "blog is the list of posts; use blog/<name>.",
        ));
    }
    if space == SITE && RESERVED.contains(&segments[0]) {
        return Err(refuse(
            "path",
            format!("Paths starting with {} are the CMS's own.", segments[0]),
        ));
    }
    Ok(())
}

/// Checks a title and summary.
pub fn check_meta(limits: &ContentLimits, title: &str, summary: &str) -> Result<(), Refusal> {
    if title.trim().is_empty() {
        return Err(refuse("title", "Give the page a title."));
    }
    if title.chars().count() > limits.title_chars {
        return Err(refuse(
            "title",
            format!("Use at most {} characters.", limits.title_chars),
        ));
    }
    if summary.chars().count() > limits.summary_chars {
        return Err(refuse(
            "summary",
            format!("Use at most {} characters.", limits.summary_chars),
        ));
    }
    Ok(())
}

/// The validation policy of every document the CMS serves.
pub fn policy(config: &Config) -> Policy {
    Policy {
        max_document_bytes: config.limits.api.bui_screen_bytes,
        // Local MinIO serves pictures over plain http; production's CDN is https.
        insecure_media_hosts: config
            .public
            .cdn_base_url
            .strip_prefix("http://")
            .and_then(|r| r.split('/').next())
            .filter(|_| config.environment == crate::config::Environment::Development)
            .map(|h| vec![h.to_owned()])
            .unwrap_or_default(),
    }
}

/// Checks one block before it is stored. A `bui` block must be a valid document on its own, use no
/// forms or inputs, and fit `bui_block_bytes`; a fragment must name a valid path (it may not exist
/// yet: an included fragment that is not published is skipped).
pub fn check_block(config: &Config, space: &str, block: &Block) -> Result<(), Refusal> {
    let limits = &config.limits.content;
    match block {
        Block::Markdown { text } => {
            if text.trim().is_empty() {
                return Err(refuse("text", "Write something."));
            }
            if text.chars().count() > limits.markdown_chars {
                return Err(refuse(
                    "text",
                    format!("Use at most {} characters.", limits.markdown_chars),
                ));
            }
        }
        Block::Bui { component } => {
            let bytes = serde_json::to_vec(component).map_or(usize::MAX, |b| b.len());
            if bytes > limits.bui_block_bytes {
                return Err(refuse(
                    "json",
                    format!("Use at most {} bytes.", limits.bui_block_bytes),
                ));
            }
            let doc = Screen::push("cms_block", "/block").body(vec![(**component).clone()]);
            if doc
                .walk()
                .iter()
                .any(|c| matches!(c, Component::Form(_)) || c.input_name().is_some())
            {
                return Err(refuse("json", "Content cannot hold forms or inputs."));
            }
            if let Err(e) = doc.validate(&policy(config)) {
                return Err(refuse("json", format!("Not a valid BUI component: {e}")));
            }
        }
        Block::Fragment { path } => {
            check_path(limits, space, path).map_err(|r| Refusal { field: "path", ..r })?
        }
        Block::Entry(e) => {
            if e.title.trim().is_empty() {
                return Err(refuse(
                    "title",
                    "Give it a title (the role, degree or project).",
                ));
            }
            for (field, value) in [
                ("title", &e.title),
                ("org", &e.org),
                ("place", &e.place),
                ("start", &e.start),
                ("end", &e.end),
            ] {
                if value.chars().count() > limits.entry_field_chars {
                    return Err(refuse(
                        field,
                        format!("Use at most {} characters.", limits.entry_field_chars),
                    ));
                }
            }
            if e.body.chars().count() > limits.markdown_chars {
                return Err(refuse(
                    "body",
                    format!("Use at most {} characters.", limits.markdown_chars),
                ));
            }
        }
        Block::Tags { label, items } => {
            if label.chars().count() > limits.entry_field_chars {
                return Err(refuse(
                    "label",
                    format!("Use at most {} characters.", limits.entry_field_chars),
                ));
            }
            if items.is_empty() {
                return Err(refuse("items", "Add at least one item."));
            }
            if items.len() > limits.tags_per_block {
                return Err(refuse(
                    "items",
                    format!("Use at most {} items.", limits.tags_per_block),
                ));
            }
            if items
                .iter()
                .any(|t| t.trim().is_empty() || t.chars().count() > limits.tag_chars)
            {
                return Err(refuse(
                    "items",
                    format!("Each item takes 1 to {} characters.", limits.tag_chars),
                ));
            }
        }
    }
    Ok(())
}

/// A one-line description of a block for the admin editor.
pub fn excerpt(block: &Block, max: usize) -> String {
    let raw = match block {
        Block::Markdown { text } => text
            .lines()
            .map(|l| l.trim_start_matches(['#', '>', '-', '*', ' ']).trim())
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_owned(),
        Block::Bui { component } => format!("{} component", component.type_name()),
        Block::Fragment { path } => format!("Includes {path}"),
        Block::Entry(e) => [e.title.as_str(), e.org.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Block::Tags { label, items } => {
            let list = items.join(", ");
            if label.is_empty() {
                list
            } else {
                format!("{label}: {list}")
            }
        }
    };
    if raw.chars().count() > max {
        let cut: String = raw.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        raw
    }
}

/// A placeholder shown when nothing of a page can be drawn.
pub fn nothing_here() -> Component {
    empty_state("Nothing here yet")
        .message("This page has no content yet.")
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::defaults().unwrap()
    }

    #[test]
    fn paths() {
        let l = &config().limits.content;
        for ok in ["home", "listing/features", "blog/hello-world-2", "a/b/c"] {
            assert!(check_path(l, "baldosa", ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Home",
            "a//b",
            "/a",
            "a/",
            "a b",
            "a--b",
            "-a",
            "a/b/c/d/e/f/g",
        ] {
            assert!(check_path(l, "baldosa", bad).is_err(), "{bad}");
        }
        assert!(check_path(l, SITE, "admin/x").is_err());
        assert!(check_path(l, SITE, "blog").is_err());
        assert!(check_path(l, SITE, "blog/hello").is_ok());
        assert!(check_path(l, "baldosa", "admin").is_ok());
    }

    #[test]
    fn blocks_round_trip_and_are_checked() {
        let c = config();
        let json = r#"[{"type":"markdown","text":"Hi"},{"type":"fragment","path":"blocks/x"},
            {"type":"bui","component":{"type":"badge","text":"New","tone":"info"}}]"#;
        let blocks: Vec<Block> = serde_json::from_str(json).unwrap();
        assert_eq!(blocks.len(), 3);
        for b in &blocks {
            check_block(&c, "baldosa", b).unwrap();
        }
        assert!(serde_json::from_str::<Block>(r#"{"type":"html","text":"<b>"}"#).is_err());
        let form: Block = serde_json::from_str(
            r#"{"type":"bui","component":{"type":"form","id":"f","children":[]}}"#,
        )
        .unwrap();
        assert_eq!(check_block(&c, "baldosa", &form).unwrap_err().field, "json");
        let bad_route: Block = serde_json::from_str(
            r#"{"type":"bui","component":{"type":"link","label":"x","action":{"type":"navigate","route":"x"}}}"#,
        )
        .unwrap();
        assert!(check_block(&c, "baldosa", &bad_route).is_err());
        assert!(check_block(&c, "baldosa", &Block::Markdown { text: " ".into() }).is_err());
    }

    #[test]
    fn routes_and_urls() {
        let c = config();
        let s = Space {
            id: "baldosa".into(),
            name: "Baldosa".into(),
            description: String::new(),
            base_path: "/baldosa".into(),
            mounted: true,
        };
        assert_eq!(s.route_of("listing/features"), "/pages/listing/features");
        assert_eq!(
            s.url_of(&c, "listing/features"),
            "https://ehsandar.dev/baldosa/pages/listing/features"
        );
        let site = Space {
            mounted: false,
            base_path: "/c".into(),
            ..s
        };
        assert_eq!(site.route_of("blog/x"), "/blog/x");
    }

    #[test]
    fn entries_tags_and_layouts() {
        let c = config();
        let l = &c.limits.content;
        let blocks: Vec<Block> = serde_json::from_str(
            r#"[{"type":"entry","title":"Engineer","start":"2021"},
                {"type":"tags","items":["Go","Rust"]}]"#,
        )
        .unwrap();
        for b in &blocks {
            check_block(&c, SITE, b).unwrap();
        }
        let Block::Entry(e) = &blocks[0] else {
            panic!("an entry")
        };
        assert_eq!(e.dates(), "2021");
        let both = Entry {
            end: "now".into(),
            ..e.clone()
        };
        assert_eq!(both.dates(), "2021 – now");
        assert_eq!(excerpt(&blocks[1], 50), "Go, Rust");
        let too_many = Block::Tags {
            label: String::new(),
            items: vec!["x".into(); l.tags_per_block + 1],
        };
        assert_eq!(check_block(&c, SITE, &too_many).unwrap_err().field, "items");

        let layout: Layout = serde_json::from_str(r#"{"print":"a4"}"#).unwrap();
        assert_eq!(layout.look, bui::DocumentLook::Screen);
        assert_eq!(
            layout.document("CV").and_then(|d| d.file_name),
            Some("CV".to_owned())
        );
        assert_eq!(Layout::default().document("CV"), None);
        assert_eq!(
            serde_json::to_string(&Layout::default()).unwrap(),
            r#"{"look":"screen"}"#
        );
        let long = Layout {
            file_name: Some("x".repeat(l.file_name_chars + 1)),
            ..layout
        };
        assert_eq!(check_layout(l, &long).unwrap_err().field, "file_name");
        assert!(serde_json::from_str::<Layout>(r#"{"print":"a3"}"#).is_err());
    }

    #[test]
    fn excerpts() {
        let b = Block::Markdown {
            text: "\n## Why a listing\nmore".into(),
        };
        assert_eq!(excerpt(&b, 50), "Why a listing");
        assert_eq!(excerpt(&b, 5), "Why …");
    }
}
