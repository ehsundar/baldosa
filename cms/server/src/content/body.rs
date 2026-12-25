//! A page's blocks as one text, which is what the editor edits (bui/docs/editor.md), and back. Prose is
//! Markdown; every other block is a fence named after its type with its fields as a JSON object:
//!
//! ````text
//! Some *prose*.
//!
//! ```tags
//! {"items":["Rust","SQL"],"label":"Skills"}
//! ```
//! ````
//!
//! Seed files (`crate::seed`) are the same text, where a `bui` fence may hold the component itself and a
//! `fragment` fence the path.

use bui_server::markdown::{Piece, fence, split_blocks};
use serde_json::{Map, Value};

use super::{Block, Refusal, check_block};
use crate::config::Config;

/// Block types written as fences: every one but `markdown`.
const FENCED: [&str; 4] = ["bui", "fragment", "entry", "tags"];

/// What people call a block type.
pub fn label(kind: &str) -> &'static str {
    match kind {
        "bui" => "BUI component",
        "fragment" => "Fragment",
        "entry" => "Entry",
        "tags" => "Tags",
        _ => "Text",
    }
}

/// The blocks as one text.
pub fn to_text(blocks: &[Block]) -> String {
    let parts: Vec<String> = blocks
        .iter()
        .map(|b| match b {
            Block::Markdown { text } => text.trim_end().to_owned(),
            other => {
                let mut v = serde_json::to_value(other).unwrap_or_default();
                if let Value::Object(m) = &mut v {
                    m.remove("type");
                }
                fence(other.type_name(), &v.to_string())
            }
        })
        .collect();
    parts.join("\n\n")
}

/// The blocks a text holds, or a sentence saying which block is wrong. Does not apply the caps:
/// [`checked`] does.
pub fn parse(text: &str) -> Result<Vec<Block>, String> {
    split_blocks(text, |name| FENCED.contains(&name))
        .into_iter()
        .map(|piece| match piece {
            Piece::Markdown(text) => Ok(Block::Markdown { text }),
            Piece::Block { kind, body } => block(&kind, &body)
                .map_err(|e| format!("{}: this block cannot be read ({e}).", label(&kind))),
        })
        .collect()
}

fn block(kind: &str, body: &str) -> Result<Block, serde_json::Error> {
    let mut fields: Map<String, Value> = match (kind, body.trim()) {
        ("fragment", path) if !path.starts_with('{') => {
            Map::from_iter([("path".to_owned(), Value::from(path))])
        }
        (_, json) => serde_json::from_str(json)?,
    };
    if kind == "bui" && fields.contains_key("type") {
        fields = Map::from_iter([("component".to_owned(), Value::Object(fields))]);
    }
    fields.insert("type".to_owned(), Value::from(kind));
    serde_json::from_value(Value::Object(fields))
}

/// The blocks of a text people wrote for the page at `path`, checked like single blocks. What is wrong is
/// a refusal of the field `body`.
pub fn checked(
    config: &Config,
    space: &str,
    path: &str,
    text: &str,
) -> Result<Vec<Block>, Refusal> {
    let limits = &config.limits.content;
    let refuse = |message: String| Refusal {
        field: "body",
        message,
    };
    if text.chars().count() > limits.page_chars {
        return Err(refuse(format!(
            "A page holds at most {} characters.",
            limits.page_chars
        )));
    }
    let blocks = parse(text).map_err(refuse)?;
    if blocks.len() > limits.blocks_per_page {
        return Err(refuse(format!(
            "A page holds at most {} blocks.",
            limits.blocks_per_page
        )));
    }
    for b in &blocks {
        let of = |message: &str| format!("{}: {message}", label(b.type_name()));
        check_block(config, space, b).map_err(|r| refuse(of(&r.message)))?;
        if matches!(b, Block::Fragment { path: p } if p == path) {
            return Err(refuse(of("A page cannot include itself.")));
        }
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::Entry;
    use serde_json::json;

    fn blocks() -> Vec<Block> {
        vec![
            Block::Markdown {
                text: "# Hello\n\n```rust\nlet x = 1;\n```".into(),
            },
            Block::Bui {
                component: Box::new(serde_json::from_value(json!({"type": "divider"})).unwrap()),
            },
            Block::Fragment {
                path: "blocks/tips".into(),
            },
            Block::Entry(Entry {
                title: "Engineer".into(),
                body: "- One\n\n```\ncode\n```".into(),
                ..Entry::default()
            }),
            Block::Tags {
                label: String::new(),
                items: vec!["Rust".into()],
            },
            Block::Markdown {
                text: "The end.".into(),
            },
        ]
    }

    #[test]
    fn blocks_survive_the_text() {
        let text = to_text(&blocks());
        assert_eq!(parse(&text).unwrap(), blocks());
        // What the editor gets back is what it sent.
        assert_eq!(to_text(&parse(&text).unwrap()), text);
        assert!(parse("").unwrap().is_empty());
        assert_eq!(to_text(&[]), "");
    }

    #[test]
    fn seed_files_write_components_and_paths_bare() {
        let text = "```bui\n{\"type\":\"divider\"}\n```\n\n```fragment\nblocks/tips\n```";
        assert_eq!(parse(text).unwrap(), blocks()[1..3]);
    }

    #[test]
    fn what_is_wrong_names_the_block() {
        let config = Config::defaults().unwrap();
        let wrong = |text: &str| checked(&config, "tiles", "a/b", text).unwrap_err();
        assert!(wrong("```tags\nnope\n```").message.starts_with("Tags: "));
        assert_eq!(
            wrong("```tags\n{\"items\":[]}\n```").message,
            "Tags: Add at least one item."
        );
        assert!(
            wrong("```entry\n{\"title\":\"x\",\"colour\":\"red\"}\n```")
                .message
                .contains("colour")
        );
        assert_eq!(
            wrong("```fragment\na/b\n```").message,
            "Fragment: A page cannot include itself."
        );
        assert!(
            wrong("```bui\n{\"type\":\"text_field\",\"name\":\"a\",\"label\":\"A\"}\n```")
                .message
                .contains("forms or inputs")
        );
        assert_eq!(wrong("```fragment\na/b\n```").field, "body");
    }
}
