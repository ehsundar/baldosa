//! Message templates (messaging/docs/messaging.md §2, ADR-0030): what may be sent, to whom, on which channels,
//! with which parameters. One TOML file per template in `messaging/server/templates/`, compiled in and
//! checked at start-up ([`Templates::load`]); the wording is a CMS document ([`crate::copy`]).

pub mod device;
pub mod params;

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::config::MessagingLimits;
pub use params::{Param, ParamType, Value as ParamValue, Values};

/// Every template file, compiled in. A new file needs its line here (a test checks the directory).
pub const FILES: &[(&str, &str)] = &[
    (
        "identity.sign-in-link.toml",
        include_str!("../../templates/identity.sign-in-link.toml"),
    ),
    (
        "mosaic.notice.toml",
        include_str!("../../templates/mosaic.notice.toml"),
    ),
    (
        "platform.contact-answer.toml",
        include_str!("../../templates/platform.contact-answer.toml"),
    ),
    (
        "platform.contact-copy.toml",
        include_str!("../../templates/platform.contact-copy.toml"),
    ),
    (
        "platform.contact-received.toml",
        include_str!("../../templates/platform.contact-received.toml"),
    ),
    (
        "platform.invitation.toml",
        include_str!("../../templates/platform.invitation.toml"),
    ),
    (
        "platform.news.toml",
        include_str!("../../templates/platform.news.toml"),
    ),
    (
        "platform.notice.toml",
        include_str!("../../templates/platform.notice.toml"),
    ),
    (
        "store.coins-asked.toml",
        include_str!("../../templates/store.coins-asked.toml"),
    ),
    (
        "store.coins-declined.toml",
        include_str!("../../templates/store.coins-declined.toml"),
    ),
    (
        "store.coins-given.toml",
        include_str!("../../templates/store.coins-given.toml"),
    ),
    (
        "store.receipt.toml",
        include_str!("../../templates/store.receipt.toml"),
    ),
    (
        "tiles.comes-down.toml",
        include_str!("../../templates/tiles.comes-down.toml"),
    ),
    (
        "tiles.comes-down-no-coins.toml",
        include_str!("../../templates/tiles.comes-down-no-coins.toml"),
    ),
    (
        "tiles.first-up.toml",
        include_str!("../../templates/tiles.first-up.toml"),
    ),
    (
        "tiles.picture-back.toml",
        include_str!("../../templates/tiles.picture-back.toml"),
    ),
    (
        "tiles.picture-hidden.toml",
        include_str!("../../templates/tiles.picture-hidden.toml"),
    ),
    (
        "tiles.rental-expiring.toml",
        include_str!("../../templates/tiles.rental-expiring.toml"),
    ),
    (
        "tiles.reported.toml",
        include_str!("../../templates/tiles.reported.toml"),
    ),
];

/// Why the templates could not be loaded (a start-up error).
#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("{file}: {source}")]
    Parse {
        file: String,
        source: Box<toml::de::Error>,
    },
    #[error("template {id}: {message}")]
    Invalid { id: String, message: String },
}

/// Why a message is sent; decides consent (§6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Transactional,
    Service,
    Invitation,
    Marketing,
}

impl Category {
    pub const ALL: [Self; 4] = [
        Self::Transactional,
        Self::Service,
        Self::Invitation,
        Self::Marketing,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transactional => "transactional",
            Self::Service => "service",
            Self::Invitation => "invitation",
            Self::Marketing => "marketing",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

/// Where a message goes. The inbox is always used; the others are external, each through a connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Inbox,
    Email,
    /// A notification on the person's mosaic devices.
    Device,
}

impl Channel {
    pub const EXTERNAL: [Self; 2] = [Self::Email, Self::Device];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Email => "email",
            Self::Device => "device",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Inbox, Self::Email, Self::Device]
            .into_iter()
            .find(|c| c.as_str() == s)
    }
}

/// A template file as written.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    id: String,
    name: String,
    category: Category,
    channels: Vec<Channel>,
    #[serde(default)]
    senders: Option<Vec<String>>,
    #[serde(default)]
    reach_never_signed_in: bool,
    #[serde(default)]
    to_address: bool,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    device: Option<device::Target>,
    #[serde(default)]
    params: Vec<Param>,
    #[serde(default)]
    sample: Map<String, Value>,
}

/// A loaded, checked message template.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    /// `<app>.<name>`, e.g. `tiles.rental-expiring`.
    pub id: String,
    /// Shown in the admin only.
    pub name: String,
    pub category: Category,
    /// The external channels it may use (the inbox is implied), in a fixed order.
    pub external: Vec<Channel>,
    /// Apps allowed to request it (`messaging` for messaging's own, such as invitations).
    pub senders: Vec<String>,
    pub reach_never_signed_in: bool,
    /// It may go to an email address instead of a person ([`MessageRequest::to_address`]); transactional, email only.
    ///
    /// [`MessageRequest::to_address`]: messaging_client::MessageRequest::to_address
    pub to_address: bool,
    /// The footer's "why you get this"; without it, the category's sentence.
    pub why: Option<String>,
    /// The `url` parameter the inbox item and the email button point at.
    pub link: Option<String>,
    /// `[device]`: where a device's notification belongs. Present exactly when `external` has the device.
    pub device: Option<device::Target>,
    pub params: Vec<Param>,
    /// Sample parameters: tests, the admin preview, "send me a test".
    pub sample: Map<String, Value>,
}

impl Template {
    /// The app that owns it: the id's prefix (`platform`, `baldosa`); its inbox items are labelled so.
    pub fn app(&self) -> &str {
        self.id.split('.').next().unwrap_or(&self.id)
    }

    pub fn param(&self, name: &str) -> Option<&Param> {
        self.params.iter().find(|p| p.name == name)
    }

    /// Whether `app` may request it.
    pub fn sent_by(&self, app: &str) -> bool {
        self.senders.iter().any(|s| s == app)
    }

    /// Checks parameters as an app sent them (unknown, missing, mistyped or out-of-rule values are
    /// refused, each with a sentence).
    pub fn check_params(
        &self,
        given: &Map<String, Value>,
        public_host: &str,
    ) -> Result<Values, Vec<String>> {
        params::check(&self.params, given, public_host)
    }
}

/// `[a-z0-9]+(-[a-z0-9]+)*`: one segment of an id.
fn is_segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `<app>.<name>`: an app id (`[a-z][a-z0-9_]*`) and a name of lower-case words joined by `-`.
pub fn is_template_id(id: &str) -> bool {
    match id.split_once('.') {
        Some((app, name)) => crate::config::is_word(app) && is_segment(name),
        None => false,
    }
}

/// `{{name}}` → `name`, if `s` is exactly one placeholder.
pub fn single_placeholder(s: &str) -> Option<&str> {
    s.trim()
        .strip_prefix("{{")?
        .strip_suffix("}}")
        .map(str::trim)
}

impl File {
    fn check(self, file: &str, limits: &MessagingLimits) -> Result<Template, TemplateError> {
        let id = self.id.clone();
        let bad = |message: String| TemplateError::Invalid {
            id: id.clone(),
            message,
        };
        if !is_template_id(&self.id) {
            return Err(bad(
                "the id must be <app>.<name> (lower-case words joined by -)".into(),
            ));
        }
        if file != format!("{}.toml", self.id) {
            return Err(bad(format!("the file must be named {}.toml", self.id)));
        }
        if self.name.trim().is_empty() {
            return Err(bad("name is empty".into()));
        }
        let mut external: Vec<Channel> = self
            .channels
            .iter()
            .copied()
            .filter(|c| *c != Channel::Inbox)
            .collect();
        external.sort();
        external.dedup();
        let senders = self
            .senders
            .clone()
            .unwrap_or_else(|| vec![self.id.split('.').next().unwrap_or_default().to_owned()]);
        if senders.is_empty() || !senders.iter().all(|s| crate::config::is_word(s)) {
            return Err(bad("senders must be app ids".into()));
        }
        if self.category == Category::Invitation && !self.reach_never_signed_in {
            return Err(bad(
                "an invitation must set reach_never_signed_in = true (it only reaches people who never signed in)".into(),
            ));
        }
        if self.to_address
            && (self.category != Category::Transactional || external != [Channel::Email])
        {
            return Err(bad(
                "to_address is for transactional email: nobody chose anything at an address".into(),
            ));
        }
        let to_devices = external.contains(&Channel::Device);
        if to_devices != self.device.is_some() {
            return Err(bad("channel device and a [device] table go together".into()));
        }
        if to_devices && self.category == Category::Invitation {
            return Err(bad("an invitation never goes to devices".into()));
        }
        if self.params.len() > limits.params_per_template {
            return Err(bad(format!(
                "at most {} parameters",
                limits.params_per_template
            )));
        }
        let mut seen = std::collections::BTreeSet::new();
        for p in &self.params {
            if !seen.insert(p.name.as_str()) {
                return Err(bad(format!("parameter {} is declared twice", p.name)));
            }
            p.check_definition(limits).map_err(bad)?;
        }
        let link = match &self.link {
            None => None,
            Some(l) => {
                let name = single_placeholder(l).ok_or_else(|| {
                    bad("link must be one placeholder, {{a url parameter}}".into())
                })?;
                match self.params.iter().find(|p| p.name == name) {
                    Some(p) if p.kind == ParamType::Url => Some(name.to_owned()),
                    _ => {
                        return Err(bad(format!(
                            "link names {name}, which is not a url parameter"
                        )));
                    }
                }
            }
        };
        let mut params = self.params;
        for p in &mut params {
            if p.kind == ParamType::Text && p.max_len.is_none() {
                p.max_len = Some(limits.param_text_chars);
            }
        }
        let sample = params::check(&params, &self.sample, "baldosa.app")
            .map_err(|problems| bad(format!("the sample is not valid: {}", problems.join(" "))))?;
        let mut device = self.device;
        if let Some(d) = &mut device {
            d.limits = limits.device;
            d.check_definition(&params).map_err(bad)?;
            d.resolve(&sample)
                .map_err(|why| bad(format!("[device] with the sample: {why}")))?;
        }
        Ok(Template {
            id: self.id,
            name: self.name,
            category: self.category,
            external,
            senders,
            reach_never_signed_in: self.reach_never_signed_in,
            to_address: self.to_address,
            why: self.why,
            link,
            device,
            params,
            sample: self.sample,
        })
    }
}

/// Every template, by id.
#[derive(Debug, Clone, Default)]
pub struct Templates {
    by_id: BTreeMap<String, Template>,
}

impl Templates {
    /// The compiled-in templates, checked against `limits`.
    pub fn load(limits: &MessagingLimits) -> Result<Self, TemplateError> {
        Self::from_files(FILES, limits)
    }

    pub fn from_files(
        files: &[(&str, &str)],
        limits: &MessagingLimits,
    ) -> Result<Self, TemplateError> {
        let mut by_id = BTreeMap::new();
        for (name, text) in files {
            let t = parse(name, text)?.check(name, limits)?;
            by_id.insert(t.id.clone(), t);
        }
        Ok(Self { by_id })
    }

    pub fn get(&self, id: &str) -> Option<&Template> {
        self.by_id.get(id)
    }

    pub fn all(&self) -> impl Iterator<Item = &Template> {
        self.by_id.values()
    }
}

fn parse(name: &str, text: &str) -> Result<File, TemplateError> {
    toml::from_str(text).map_err(|e| TemplateError::Parse {
        file: (*name).to_owned(),
        source: Box::new(e),
    })
}

/// Why `now` cannot replace `released` (the template as it went live): every change must keep apps'
/// requests and stored messages valid. Empty: additive.
pub fn breaking_changes(released: &Template, now: &Template) -> Vec<String> {
    let mut out = Vec::new();
    if released.category != now.category {
        out.push("the category changed".to_owned());
    }
    for c in &released.external {
        if !now.external.contains(c) {
            out.push(format!("channel {} was removed", c.as_str()));
        }
    }
    for s in &released.senders {
        if !now.senders.contains(s) {
            out.push(format!("sender {s} was removed"));
        }
    }
    if released.reach_never_signed_in && !now.reach_never_signed_in {
        out.push("reach_never_signed_in was turned off".to_owned());
    }
    for old in &released.params {
        match now.param(&old.name) {
            None => out.push(format!("parameter {} was removed", old.name)),
            Some(new) => out.extend(
                old.tightened_by(new)
                    .into_iter()
                    .map(|why| format!("parameter {}: {why}", old.name)),
            ),
        }
    }
    for new in &now.params {
        if released.param(&new.name).is_none() && new.required {
            out.push(format!("new parameter {} must be optional", new.name));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn limits() -> MessagingLimits {
        Config::defaults().unwrap().limits.messaging
    }

    #[test]
    fn every_file_in_the_directory_is_compiled_in_and_valid() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".toml"))
            .collect();
        on_disk.sort();
        let mut compiled: Vec<String> = FILES.iter().map(|(n, _)| (*n).to_owned()).collect();
        compiled.sort();
        assert_eq!(on_disk, compiled);
        let t = Templates::load(&limits()).unwrap();
        let inv = t.get("platform.invitation").unwrap();
        assert_eq!(inv.app(), "platform");
        assert_eq!(inv.category, Category::Invitation);
        assert_eq!(inv.external, vec![Channel::Email]);
        assert!(inv.sent_by("messaging"));
        assert!(!inv.sent_by("platform"));
        assert_eq!(inv.link.as_deref(), Some("join_url"));
    }

    #[test]
    fn released_templates_change_additively() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/templates/.released");
        let now = Templates::load(&limits()).unwrap();
        for entry in std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".toml") {
                continue;
            }
            let text = std::fs::read_to_string(entry.path()).unwrap();
            let released = parse(&name, &text)
                .unwrap()
                .check(&name, &limits())
                .unwrap();
            let current = now
                .get(&released.id)
                .unwrap_or_else(|| panic!("released template {} was removed", released.id));
            let problems = breaking_changes(&released, current);
            assert!(
                problems.is_empty(),
                "{}: {} (a breaking change needs a new template id)",
                released.id,
                problems.join("; ")
            );
        }
    }

    const BASE: &str = r#"
id = "tiles.rental-expiring"
name = "Rental about to expire"
category = "transactional"
channels = ["inbox", "email"]
link = "{{tile_url}}"
[[params]]
name = "x"
type = "integer"
min = 0
[[params]]
name = "tile_url"
type = "url"
[[params]]
name = "ad_title"
type = "text"
max_len = 60
required = false
[sample]
x = 12
tile_url = "https://baldosa.app/tiles/@12,40"
"#;

    fn one(text: &str) -> Result<Template, TemplateError> {
        Templates::from_files(&[("tiles.rental-expiring.toml", text)], &limits())
            .map(|t| t.get("tiles.rental-expiring").cloned().unwrap())
    }

    #[test]
    fn bad_templates_are_refused() {
        let ok = one(BASE).unwrap();
        assert_eq!(ok.senders, vec!["tiles"]);
        for (what, text) in [
            (
                "unknown key",
                BASE.replace("name = \"x\"", "name = \"x\"\ncolour = 1"),
            ),
            ("link to a non-url", BASE.replace("{{tile_url}}", "{{x}}")),
            (
                "long text",
                BASE.replace("max_len = 60", "max_len = 100000"),
            ),
            ("bad sample", BASE.replace("x = 12", "x = -1")),
            ("unknown sample", BASE.replace("x = 12", "x = 12\ny = 1")),
            ("twice", BASE.replace("name = \"tile_url\"", "name = \"x\"")),
            (
                "bad id",
                BASE.replace("tiles.rental-expiring\"", "Baldosa.x\""),
            ),
            (
                "invitation for members",
                BASE.replace("\"transactional\"", "\"invitation\""),
            ),
        ] {
            assert!(one(&text).is_err(), "{what}");
        }
        assert!(
            Templates::from_files(&[("other.toml", BASE)], &limits()).is_err(),
            "file name"
        );
    }

    #[test]
    fn the_device_table_is_checked() {
        let base = BASE
            .replace("\"email\"]", "\"email\", \"device\"]")
            .replace(
                "[[params]]\nname = \"x\"",
                "[device]\napp = \"tiles\"\nroute = \"/at/{{x}}\"\n[[params]]\nname = \"x\"",
            );
        let t = one(&base).unwrap();
        assert_eq!(t.external, vec![Channel::Email, Channel::Device]);
        let d = t.device.as_ref().unwrap();
        assert_eq!(d.sound, device::Sound::Notice);
        let at = |x: i64| d.resolve(&Values::from([("x".into(), ParamValue::Integer(x))]));
        assert_eq!(at(1234), Ok(("tiles".into(), "/at/1234".into())));
        let bare = one(&base.replace("route = \"/at/{{x}}\"\n", "")).unwrap();
        assert_eq!(bare.device.unwrap().route, "/");
        let long = format!("/{}", "a".repeat(127));
        for (what, text) in [
            ("no table", BASE.replace("\"email\"]", "\"device\"]")),
            ("no channel", base.replace(", \"device\"]", "]")),
            (
                "app id",
                base.replace("\"tiles\"\nroute", "\"Tiles\"\nroute"),
            ),
            (
                "long app id",
                base.replace("\"tiles\"\nroute", "\"abcdefghijklmnop\"\nroute"),
            ),
            ("unknown parameter", base.replace("/at/{{x}}", "/at/{{y}}")),
            (
                "a url parameter",
                base.replace("/at/{{x}}", "/{{tile_url}}"),
            ),
            ("malformed", base.replace("/at/{{x}}", "/at/{{X}}")),
            ("relative route", base.replace("/at/{{x}}", "at/{{x}}")),
            ("long route", base.replace("/at/{{x}}", &long)),
            (
                "unknown sound",
                base.replace("app = \"tiles\"", "app = \"tiles\"\nsound = \"bang\""),
            ),
            (
                "invitation",
                base.replace(
                    "\"transactional\"",
                    "\"invitation\"\nreach_never_signed_in = true",
                ),
            ),
        ] {
            assert_ne!(text, base, "{what}");
            assert!(one(&text).is_err(), "{what}");
        }
    }

    #[test]
    fn breaking_changes_are_found() {
        let released = one(BASE).unwrap();
        let additive = one(&format!(
            "{}\n",
            BASE.replace("max_len = 60", "max_len = 80").replace(
                "[sample]",
                "[[params]]\nname = \"note\"\ntype = \"text\"\nrequired = false\n[sample]"
            )
        ))
        .unwrap();
        assert!(breaking_changes(&released, &additive).is_empty());
        let tighter = one(&BASE.replace("max_len = 60", "max_len = 40")).unwrap();
        assert_eq!(breaking_changes(&released, &tighter).len(), 1);
        let retyped = one(&BASE
            .replace(
                "name = \"ad_title\"\ntype = \"text\"",
                "name = \"ad_title\"\ntype = \"integer\"",
            )
            .replace("max_len = 60\n", ""))
        .unwrap();
        assert!(!breaking_changes(&released, &retyped).is_empty());
        let fewer = one(&BASE.replace("[\"inbox\", \"email\"]", "[\"inbox\"]")).unwrap();
        assert!(!breaking_changes(&released, &fewer).is_empty());
        let required = one(&BASE.replace(
            "[sample]",
            "[[params]]\nname = \"note\"\ntype = \"text\"\n[sample]\nnote = \"n\"",
        ))
        .unwrap();
        assert!(!breaking_changes(&released, &required).is_empty());
    }
}
