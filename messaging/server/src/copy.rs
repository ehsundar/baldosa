//! Copy: the wording of a message template, a CMS document of template `messaging.copy` with
//! `external_ref = message:<id>` (messaging/docs/messaging.md §3). Messaging keeps every revision it receives
//! and uses the newest valid one; [`check`] decides whether a revision is valid for its template.
//!
//! Placeholders are `{{name}}` and nothing else. A `url` parameter may only be a Markdown link's target,
//! exactly `[label]({{name}})`; every other parameter is text wherever it appears.

use serde::{Deserialize, Serialize};

use crate::templates::{Channel, ParamType, Template};

/// The CMS template of copy documents.
pub const CMS_TEMPLATE: &str = "messaging.copy";
/// `external_ref` of a template's copy document: `message:<template id>`.
pub const REF_PREFIX: &str = "message:";

/// The fields of one copy revision (`messaging.copy`'s fields; empty when not set).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CopyFields {
    pub email_subject: String,
    pub email_preheader: String,
    /// Markdown.
    pub email_body: String,
    /// The label of the `link` button; none when empty.
    pub email_button: String,
    pub inbox_title: String,
    /// Markdown.
    pub inbox_body: String,
    /// A device notification's title and text: plain lines.
    pub push_title: String,
    pub push_body: String,
}

/// Whether a field is Markdown (placeholders become escaped text, links may use url parameters) or a
/// plain line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Line,
    Markdown,
}

impl CopyFields {
    /// Every field with its name and kind.
    pub fn fields(&self) -> [(&'static str, &str, FieldKind); 8] {
        [
            ("email_subject", &self.email_subject, FieldKind::Line),
            ("email_preheader", &self.email_preheader, FieldKind::Line),
            ("email_body", &self.email_body, FieldKind::Markdown),
            ("email_button", &self.email_button, FieldKind::Line),
            ("inbox_title", &self.inbox_title, FieldKind::Line),
            ("inbox_body", &self.inbox_body, FieldKind::Markdown),
            ("push_title", &self.push_title, FieldKind::Line),
            ("push_body", &self.push_body, FieldKind::Line),
        ]
    }

    /// The copy as a CMS document's fields (a `serde_json` object; unknown fields are ignored, so a
    /// later field such as `sms_text` does not refuse older copy).
    pub fn from_json(v: &serde_json::Value) -> Self {
        let get = |k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            email_subject: get("email_subject"),
            email_preheader: get("email_preheader"),
            email_body: get("email_body"),
            email_button: get("email_button"),
            inbox_title: get("inbox_title"),
            inbox_body: get("inbox_body"),
            push_title: get("push_title"),
            push_body: get("push_body"),
        }
    }
}

/// One `{{name}}` in a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder<'a> {
    pub name: &'a str,
    /// Byte range of the whole `{{…}}`.
    pub start: usize,
    pub end: usize,
    /// It is exactly a Markdown link's target: `]({{name}})`.
    pub link_target: bool,
}

/// The placeholders of `text`, in order. `{{` without a closing `}}`, or with something other than a
/// name inside, is plain text.
pub fn placeholders(text: &str) -> Vec<Placeholder<'_>> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find("{{").map(|i| from + i) {
        let Some(close) = text[open + 2..].find("}}").map(|i| open + 2 + i) else {
            break;
        };
        let name = text[open + 2..close].trim();
        if crate::config::is_word(name) {
            let end = close + 2;
            let link_target = text[..open].ends_with("](") && text[end..].starts_with(')');
            out.push(Placeholder {
                name,
                start: open,
                end,
                link_target,
            });
            from = end;
        } else {
            from = open + 2;
        }
    }
    out
}

/// Fills the placeholders of `text`: `value(name, link_target)` gives each one's replacement.
pub fn fill(text: &str, mut value: impl FnMut(&str, bool) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for p in placeholders(text) {
        out.push_str(&text[at..p.start]);
        out.push_str(&value(p.name, p.link_target));
        at = p.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Why `copy` cannot be used for `template` (empty: valid). Sentences, for the admin.
pub fn check(template: &Template, copy: &CopyFields) -> Vec<String> {
    let mut problems = Vec::new();
    for (field, text, kind) in copy.fields() {
        for p in placeholders(text) {
            match template.param(p.name) {
                None => problems.push(format!(
                    "{field}: {{{{{}}}}} is not a parameter of {}.",
                    p.name, template.id
                )),
                Some(param) if param.kind == ParamType::Url => {
                    if kind == FieldKind::Line || !p.link_target {
                        problems.push(format!(
                            "{field}: {{{{{}}}}} is a link and may only be a link's target, as [label]({{{{{}}}}}).",
                            p.name, p.name
                        ));
                    }
                }
                Some(_) if p.link_target => problems.push(format!(
                    "{field}: {{{{{}}}}} is not a link, so it cannot be a link's target.",
                    p.name
                )),
                Some(_) => {}
            }
        }
    }
    if copy.inbox_title.trim().is_empty() {
        problems
            .push("inbox_title: every message is kept in the inbox, so it needs a title.".into());
    }
    if template.external.contains(&Channel::Email) {
        if copy.email_subject.trim().is_empty() {
            problems.push("email_subject: the template sends email, so it needs a subject.".into());
        }
        if copy.email_body.trim().is_empty() {
            problems.push("email_body: the template sends email, so it needs a body.".into());
        }
    }
    if template.external.contains(&Channel::Device) {
        for (field, text) in [
            ("push_title", &copy.push_title),
            ("push_body", &copy.push_body),
        ] {
            if text.trim().is_empty() {
                problems.push(format!(
                    "{field}: the template notifies devices, so it needs one."
                ));
            }
        }
    }
    if !copy.email_button.trim().is_empty() && template.link.is_none() {
        problems.push("email_button: the template has no link for a button.".into());
    }
    problems
}

/// A copy seed file (`messaging/server/copy/<id>.md`): TOML front matter between `+++` lines holding
/// every field; nothing may follow it.
pub fn parse_seed(text: &str) -> Result<CopyFields, String> {
    let rest = text
        .trim_start()
        .strip_prefix("+++")
        .ok_or("a copy seed starts with +++")?;
    let (front, after) = rest
        .split_once("\n+++")
        .ok_or("the front matter must end with a +++ line")?;
    if !after.trim().is_empty() {
        return Err("nothing may follow the front matter: every field is in it".into());
    }
    toml::from_str(front).map_err(|e| e.to_string())
}

/// Every copy seed, compiled in: `(template id, file)`. The CMS's `cms seed` reads the same files.
pub const SEEDS: &[(&str, &str)] = &[
    (
        "identity.sign-in-link",
        include_str!("../copy/identity.sign-in-link.md"),
    ),
    ("mosaic.notice", include_str!("../copy/mosaic.notice.md")),
    (
        "platform.contact-answer",
        include_str!("../copy/platform.contact-answer.md"),
    ),
    (
        "platform.contact-copy",
        include_str!("../copy/platform.contact-copy.md"),
    ),
    (
        "platform.contact-received",
        include_str!("../copy/platform.contact-received.md"),
    ),
    (
        "platform.invitation",
        include_str!("../copy/platform.invitation.md"),
    ),
    ("platform.news", include_str!("../copy/platform.news.md")),
    (
        "platform.notice",
        include_str!("../copy/platform.notice.md"),
    ),
    (
        "store.coins-asked",
        include_str!("../copy/store.coins-asked.md"),
    ),
    (
        "store.coins-declined",
        include_str!("../copy/store.coins-declined.md"),
    ),
    (
        "store.coins-given",
        include_str!("../copy/store.coins-given.md"),
    ),
    ("store.receipt", include_str!("../copy/store.receipt.md")),
    (
        "tiles.comes-down",
        include_str!("../copy/tiles.comes-down.md"),
    ),
    (
        "tiles.comes-down-no-coins",
        include_str!("../copy/tiles.comes-down-no-coins.md"),
    ),
    ("tiles.first-up", include_str!("../copy/tiles.first-up.md")),
    (
        "tiles.picture-back",
        include_str!("../copy/tiles.picture-back.md"),
    ),
    (
        "tiles.picture-hidden",
        include_str!("../copy/tiles.picture-hidden.md"),
    ),
    (
        "tiles.rental-expiring",
        include_str!("../copy/tiles.rental-expiring.md"),
    ),
    ("tiles.reported", include_str!("../copy/tiles.reported.md")),
];

/// The seeded copy of `template` (what is sent before the CMS has any, tests and the admin's preview); empty when it has none.
pub fn seed(template: &str) -> &'static str {
    SEEDS
        .iter()
        .find(|(id, _)| *id == template)
        .map_or("", |(_, file)| file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, templates::Templates};

    fn templates() -> Templates {
        Templates::load(&Config::defaults().unwrap().limits.messaging).unwrap()
    }

    #[test]
    fn placeholders_are_found_and_filled() {
        let t = "Hi {{name}}, see [here]({{url}}) {{ x }} {{Bad}} {{open";
        let names: Vec<_> = placeholders(t)
            .iter()
            .map(|p| (p.name, p.link_target))
            .collect();
        assert_eq!(names, [("name", false), ("url", true), ("x", false)]);
        assert_eq!(
            fill(t, |n, link| if link {
                "L".into()
            } else {
                n.to_uppercase()
            }),
            "Hi NAME, see [here](L) X {{Bad}} {{open"
        );
    }

    #[test]
    fn every_template_has_a_valid_seed_and_every_seed_a_template() {
        let ts = templates();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/copy");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".md"))
            .collect();
        on_disk.sort();
        let mut seeds: Vec<String> = SEEDS.iter().map(|(id, _)| format!("{id}.md")).collect();
        seeds.sort();
        assert_eq!(on_disk, seeds);
        for t in ts.all() {
            let (_, text) = SEEDS
                .iter()
                .find(|(id, _)| *id == t.id)
                .unwrap_or_else(|| panic!("{} has no copy seed", t.id));
            let copy = parse_seed(text).unwrap();
            assert_eq!(check(t, &copy), Vec::<String>::new(), "{}", t.id);
        }
    }

    #[test]
    fn bad_copy_is_refused() {
        let ts = templates();
        let t = ts.get("platform.invitation").unwrap();
        let good = parse_seed(seed("platform.invitation")).unwrap();
        let mut c = good.clone();
        c.email_body = "Hello {{nobody}}, [go]({{inviter}}) {{join_url}}".into();
        c.email_subject = "Go to {{join_url}}".into();
        c.inbox_title = " ".into();
        let problems = check(t, &c);
        assert_eq!(problems.len(), 5, "{problems:?}");
        let mut c = good;
        c.email_body = String::new();
        assert_eq!(check(t, &c).len(), 1);
    }

    #[test]
    fn device_copy_is_needed_only_by_templates_that_use_it() {
        let ts = templates();
        let t = ts.get("mosaic.notice").unwrap();
        let mut c = parse_seed(seed("mosaic.notice")).unwrap();
        c.push_title = String::new();
        c.push_body = " ".into();
        let problems = check(t, &c);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("push_title") && problems[1].starts_with("push_body"));
        c.push_title = "{{headline}}".into();
        c.push_body = "{{nobody}}".into();
        assert_eq!(check(t, &c).len(), 1);
        // Older copy of an email template has neither field and stays valid.
        let email = parse_seed(seed("platform.notice")).unwrap();
        assert!(email.push_title.is_empty());
        assert!(check(ts.get("platform.notice").unwrap(), &email).is_empty());
    }

    #[test]
    fn seeds_need_front_matter_only() {
        assert!(parse_seed("+++\ninbox_title = \"x\"\n+++\n").is_ok());
        assert!(parse_seed("+++\ninbox_title = \"x\"\n+++\nbody").is_err());
        assert!(parse_seed("+++\nother = \"x\"\n+++\n").is_err());
        assert!(parse_seed("inbox_title = \"x\"").is_err());
    }
}
