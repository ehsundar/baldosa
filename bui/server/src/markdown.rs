//! Markdown → BUI, on the server (clients never parse Markdown; ADR-0008). Feature `markdown`; used by
//! the CMS (pages, `markdown` fields) and messaging (inbox bodies).
//!
//! | Markdown | BUI |
//! |---|---|
//! | `#` heading | `text` style `title`; `##` and deeper: `headline` |
//! | paragraph | `rich_text` (bold, italic, links) |
//! | list item | `rich_text` starting with `•`, `◦` (nested) or its number |
//! | `> quote` | a `card` holding the quoted blocks |
//! | fenced or indented code | `text` style `mono` |
//! | `![alt](https://…)` | `image`, aspect `original` |
//! | `---` | `divider` |
//!
//! Links: `/route` navigates in the app showing the page; `https://` opens the address (trusted on
//! our own origin); `mailto:` opens mail. Anything else stays plain text. Raw HTML is dropped.

use bui::{Action, Aspect, Component, TextStyle, build::*, validate::check_route};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

/// What a link may point at.
fn link_action(url: &str, own_host: &str) -> Option<Action> {
    if url.starts_with('/') && !url.starts_with("//") {
        return check_route(url).ok().map(|()| Action::navigate(url));
    }
    if let Some(rest) = url.strip_prefix("https://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        if host.is_empty() || url.chars().any(char::is_whitespace) {
            return None;
        }
        return Some(if host.eq_ignore_ascii_case(own_host) {
            Action::open_url_trusted(url)
        } else {
            Action::open_url(url)
        });
    }
    url.strip_prefix("mailto:")
        .filter(|a| a.contains('@'))
        .map(|_| Action::open_url(url))
}

struct ListCtx {
    next_number: Option<u64>,
    /// Where the list's items start in `out` (outermost list only), to group them tightly.
    from: usize,
}

#[derive(Default)]
struct Converter<'h> {
    own_host: &'h str,
    out: Vec<Component>,
    spans: Vec<bui::Span>,
    /// Some text other than a list marker is waiting in `spans`.
    has_text: bool,
    bold: u32,
    italic: u32,
    link: Option<Action>,
    heading: Option<HeadingLevel>,
    code: Option<String>,
    image: Option<(String, String)>,
    lists: Vec<ListCtx>,
    quotes: Vec<usize>,
}

impl Converter<'_> {
    fn push_text(&mut self, t: &str) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(t);
            return;
        }
        if let Some(code) = &mut self.code {
            code.push_str(t);
            return;
        }
        let mut s = span(t);
        if self.bold > 0 {
            s = s.bold();
        }
        if self.italic > 0 {
            s = s.italic();
        }
        if let Some(a) = &self.link {
            s = s.link(a.clone());
        }
        if !t.trim().is_empty() {
            self.has_text = true;
        }
        self.spans.push(s);
    }

    /// Emits the waiting spans as a paragraph (or a heading).
    fn flush(&mut self) {
        let spans = std::mem::take(&mut self.spans);
        let had_text = std::mem::replace(&mut self.has_text, false);
        if !had_text {
            return;
        }
        if let Some(level) = self.heading {
            let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
            let style = if level == HeadingLevel::H1 {
                TextStyle::Title
            } else {
                TextStyle::Headline
            };
            self.out.push(text(plain.trim()).style(style).into());
            return;
        }
        // Merge neighbours with the same formatting, so links and words stay whole.
        let mut merged: Vec<bui::Span> = Vec::new();
        for s in spans {
            match merged.last_mut() {
                Some(last)
                    if last.bold == s.bold && last.italic == s.italic && last.link == s.link =>
                {
                    last.text.push_str(&s.text);
                }
                _ => merged.push(s),
            }
        }
        if let Some(first) = merged.first_mut() {
            first.text = first
                .text
                .trim_start_matches(|c: char| c.is_ascii_whitespace())
                .to_owned();
        }
        if let Some(last) = merged.last_mut() {
            last.text = last.text.trim_end().to_owned();
        }
        merged.retain(|s| !s.text.is_empty());
        self.out.push(rich_text(merged).into());
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {}
            Tag::Heading { level, .. } => {
                self.flush();
                self.heading = Some(level);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes.push(self.out.len());
            }
            Tag::CodeBlock(_) => {
                self.flush();
                self.code = Some(String::new());
            }
            Tag::List(start) => {
                self.flush();
                let from = self.out.len();
                self.lists.push(ListCtx {
                    next_number: start,
                    from,
                });
            }
            Tag::Item => {
                self.flush();
                let depth = self.lists.len();
                let marker = match self.lists.last_mut() {
                    Some(ListCtx {
                        next_number: Some(n),
                        ..
                    }) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ if depth > 1 => "◦ ".to_owned(),
                    _ => "• ".to_owned(),
                };
                let indent = "\u{2003}".repeat(depth.saturating_sub(1));
                self.spans.push(span(format!("{indent}{marker}")));
            }
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Link { dest_url, .. } => self.link = link_action(&dest_url, self.own_host),
            Tag::Image { dest_url, .. } => {
                self.flush();
                self.image = Some((dest_url.into_string(), String::new()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Item => self.flush(),
            TagEnd::Heading(_) => {
                self.flush();
                self.heading = None;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                if let Some(from) = self.quotes.pop() {
                    let quoted: Vec<Component> = self.out.drain(from..).collect();
                    if !quoted.is_empty() {
                        self.out.push(card(quoted).into());
                    }
                }
            }
            TagEnd::CodeBlock => {
                if let Some(code) = self.code.take() {
                    let code = code.trim_end();
                    if !code.is_empty() {
                        self.out.push(text(code).style(TextStyle::Mono).into());
                    }
                }
            }
            TagEnd::List(_) => {
                self.flush();
                if let Some(list) = self.lists.pop()
                    && self.lists.is_empty()
                {
                    let items: Vec<Component> = self.out.drain(list.from..).collect();
                    if !items.is_empty() {
                        self.out
                            .push(vstack(items).spacing(bui::Spacing::Xs).into());
                    }
                }
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Link => self.link = None,
            TagEnd::Image => {
                if let Some((url, alt)) = self.image.take()
                    && url.starts_with("https://")
                    && !url.chars().any(char::is_whitespace)
                {
                    self.out
                        .push(image(url, alt.trim()).aspect(Aspect::Original).into());
                }
            }
            _ => {}
        }
    }
}

/// Converts Markdown to BUI components. `own_host` is the platform's host (`ehsandar.dev`).
pub fn to_components(markdown: &str, own_host: &str) -> Vec<Component> {
    let mut c = Converter {
        own_host,
        ..Converter::default()
    };
    for event in Parser::new(markdown) {
        match event {
            Event::Start(tag) => c.start(tag),
            Event::End(tag) => c.end(tag),
            Event::Text(t) | Event::Code(t) => c.push_text(&t),
            Event::SoftBreak => c.push_text(" "),
            Event::HardBreak => c.push_text("\n"),
            Event::Rule => {
                c.flush();
                c.out.push(divider().into());
            }
            // Raw HTML, footnotes, maths, task markers: not part of our Markdown.
            _ => {}
        }
    }
    c.flush();
    c.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn convert(md: &str) -> Value {
        serde_json::to_value(to_components(md, "ehsandar.dev")).unwrap()
    }

    #[test]
    fn headings_paragraphs_and_inline_formatting() {
        let v = convert("# Title\n\n## Sub *x*\n\nSome **bold** and *italic*, [a link](/pages/x).");
        assert_eq!(
            v[0],
            json!({"type": "text", "text": "Title", "style": "title", "tone": "default"})
        );
        assert_eq!(v[1]["text"], "Sub x");
        assert_eq!(v[1]["style"], "headline");
        let spans = &v[2]["spans"];
        assert_eq!(spans[0], json!({"text": "Some "}));
        assert_eq!(spans[1], json!({"text": "bold", "bold": true}));
        assert_eq!(spans[3], json!({"text": "italic", "italic": true}));
        assert_eq!(
            spans[5],
            json!({"text": "a link", "link": {"type": "navigate", "route": "/pages/x"}})
        );
    }

    #[test]
    fn links_are_allow_listed() {
        let v = convert(
            "[own](https://ehsandar.dev/c/) [far](https://example.com) [js](javascript:alert(1)) [mail](mailto:a@b.c)",
        );
        let spans = v[0]["spans"].as_array().unwrap();
        let own = spans.iter().find(|s| s["text"] == "own").unwrap();
        assert_eq!(own["link"]["trusted"], true);
        let far = spans.iter().find(|s| s["text"] == "far").unwrap();
        assert_eq!(far["link"]["type"], "open_url");
        assert!(far["link"].get("trusted").is_none());
        assert!(spans.iter().all(
            |s| !s["text"].as_str().unwrap().contains("javascript") || s.get("link").is_none()
        ));
        let js = spans
            .iter()
            .find(|s| s["text"].as_str().unwrap().contains("js"));
        assert!(js.is_none_or(|s| s.get("link").is_none()));
        assert!(
            spans
                .iter()
                .any(|s| s["text"] == "mail" && s["link"]["type"] == "open_url")
        );
    }

    #[test]
    fn lists_quotes_code_images_and_rules() {
        let v = convert(
            "- one\n- two\n  - deep\n\n1. first\n2. second\n\n> quoted\n\n```\ncode\n```\n\n![Alt](https://cdn.test/a.webp)\n\n![no](http://x/a.png)\n\n---\n\n<b>html</b>",
        );
        let mut flat = Vec::new();
        for c in v.as_array().unwrap() {
            if c["type"] == "vstack" {
                flat.extend(c["children"].as_array().unwrap().iter().cloned());
            } else {
                flat.push(c.clone());
            }
        }
        assert_eq!(v[0]["type"], "vstack");
        assert_eq!(v[0]["spacing"], "xs");
        let v = Value::Array(flat);
        let texts: Vec<String> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|c| match c["type"].as_str().unwrap() {
                "rich_text" => c["spans"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s["text"].as_str().unwrap())
                    .collect(),
                t => t.to_owned(),
            })
            .collect();
        assert_eq!(
            texts,
            [
                "• one",
                "• two",
                "\u{2003}◦ deep",
                "1. first",
                "2. second",
                "card",
                "text",
                "image",
                "divider",
                "html"
            ]
        );
        assert_eq!(v[5]["children"][0]["spans"][0]["text"], "quoted");
        assert_eq!(v[6]["style"], "mono");
        assert_eq!(v[7]["alt"], "Alt");
    }

    #[test]
    fn output_is_a_valid_bui_document() {
        let md = "# Hello\n\nA paragraph with **bold**, *italic* and [a link](https://ehsandar.dev/c/).\n\n\
                  ## Lists\n\n- one\n- two\n  - deep\n\n1. first\n2. second\n\n> A quote.\n\n\
                  ```\nlet x = 1;\n```\n\n![A picture](https://cdn.test/a.webp)\n\n---\n\nThe end.";
        let screen = bui::Screen::push("t", "/t").body(to_components(md, "ehsandar.dev"));
        let policy = bui::validate::Policy {
            max_document_bytes: 100_000,
            ..Default::default()
        };
        screen.validate(&policy).unwrap();
    }
}
