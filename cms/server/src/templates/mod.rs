//! Templates (cms/docs/content-templates.md §2, ADR-0029): what a document may hold, how each field is
//! validated, how a document is shown and what its form looks like. Templates are TOML files in
//! `cms/server/templates/`, compiled into the binary and checked at start-up ([`Templates::load`]).

pub mod validate;

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::config::DocumentLimits;

/// Every template file, compiled in. A new file needs its line here (a test checks the directory).
pub const FILES: &[(&str, &str)] = &[
    (
        "tiles.ad.toml",
        include_str!("../../templates/tiles.ad.toml"),
    ),
    (
        "todos.task-body.toml",
        include_str!("../../templates/todos.task-body.toml"),
    ),
    (
        "messaging.copy.toml",
        include_str!("../../templates/messaging.copy.toml"),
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

/// Who may create documents of a template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Create {
    /// Any signed-in person with the action's permission.
    Member,
    /// Editors (`cms.admin.*`) only.
    Editor,
    /// Only the app of the template's space, through the internal API.
    App,
    /// Nobody any more (a retired template whose documents remain).
    None,
}

/// Who may read a template's documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Read {
    /// Anyone, the live revision.
    Public,
    /// Only the owner.
    Owner,
}

/// When a saved draft becomes live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Publish {
    /// Every save is a new live revision.
    OnSave,
    /// An explicit Publish.
    Draft,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub create: Create,
    pub read: Read,
    pub publish: Publish,
    /// At most `limits.documents.documents_per_owner`.
    #[serde(default)]
    pub max_per_owner: Option<u32>,
}

/// A field's type (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    LongText,
    Markdown,
    Url,
    Email,
    Colour,
    Choice,
    Number,
    Boolean,
    Image,
    Images,
}

impl FieldType {
    /// Holds text (lengths apply).
    pub fn is_text(self) -> bool {
        matches!(
            self,
            Self::Text | Self::LongText | Self::Markdown | Self::Url | Self::Email
        )
    }

    /// Holds image ids.
    pub fn is_image(self) -> bool {
        matches!(self, Self::Image | Self::Images)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    pub label: String,
    #[serde(default)]
    pub help: Option<String>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub min_len: Option<u32>,
    #[serde(default)]
    pub max_len: Option<u32>,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    #[serde(default)]
    pub step: Option<i64>,
    #[serde(default)]
    pub min_items: Option<u32>,
    #[serde(default)]
    pub max_items: Option<u32>,
    #[serde(default)]
    pub options: Vec<ChoiceOption>,
    /// Visible lines of a text area.
    #[serde(default)]
    pub lines: Option<u32>,
}

impl Field {
    /// The longest value in characters (the field's own cap, else the limit for its type).
    pub fn max_chars(&self, limits: &DocumentLimits) -> u32 {
        let cap = if self.kind == FieldType::Markdown {
            limits.field_markdown_chars
        } else {
            limits.field_text_chars
        };
        self.max_len.map_or(cap, |m| m.min(cap))
    }

    /// The most images (`image`: 1).
    pub fn max_images(&self, limits: &DocumentLimits) -> u32 {
        if self.kind == FieldType::Image {
            1
        } else {
            self.max_items
                .unwrap_or(limits.field_items)
                .min(limits.field_items)
        }
    }

    /// The fewest images.
    pub fn min_images(&self) -> u32 {
        match (self.kind, self.required) {
            (FieldType::Image, true) => 1,
            (FieldType::Image, false) => 0,
            _ => self.min_items.unwrap_or(u32::from(self.required)),
        }
    }
}

/// Island shown at the top of a form, following the form's inputs (only `tile_preview` today).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub island: String,
    pub image: String,
    pub title: String,
    #[serde(default)]
    pub accent: Option<String>,
}

/// The form of a **new** document, when it asks for less than the edit form (`[form.new]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewForm {
    /// The fields asked for, in order; every required one among them. The rest waits for *Edit*.
    pub fields: Vec<String>,
    /// The screen's title instead of "New {noun}".
    pub title: String,
    /// The button instead of "Save".
    pub submit_label: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormSpec {
    #[serde(default)]
    pub new: Option<NewForm>,
    /// Field order in the form; fields not named follow in file order.
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub preview: Option<Preview>,
    /// An editor fragment of the template's space shown under the form.
    #[serde(default)]
    pub tips: Option<String>,
    #[serde(default)]
    pub submit_label: Option<String>,
}

/// A display node (§2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Hero,
    Gallery,
    Title,
    Text,
    Markdown,
    Link,
    Contact,
    Facts,
    Owner,
    Divider,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewNode {
    pub node: NodeKind,
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    /// `gallery`: the first image shown.
    #[serde(default)]
    pub from: Option<usize>,
    /// `facts`: the fields listed.
    #[serde(default)]
    pub fields: Vec<String>,
}

/// One projected value (§8.1): what subscribing apps may keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Projected {
    /// The field's value as stored.
    Field(String),
    /// The image at this index of an image field: id, status, accent colour, master hash.
    ImageAt(String, usize),
    /// The field as plain text (Markdown stripped), capped at `limits.documents.projection_text_chars`.
    Plain(String),
}

impl Projected {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some(inner) = s.strip_prefix("plain(").and_then(|r| r.strip_suffix(')')) {
            return Some(Self::Plain(inner.trim().to_owned()));
        }
        if let Some((name, rest)) = s.split_once('[') {
            let index = rest.strip_suffix(']')?.trim().parse().ok()?;
            return Some(Self::ImageAt(name.trim().to_owned(), index));
        }
        Some(Self::Field(s.to_owned()))
    }

    pub fn field(&self) -> &str {
        match self {
            Self::Field(f) | Self::ImageAt(f, _) | Self::Plain(f) => f,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateFile {
    id: String,
    space: String,
    name: String,
    plural: String,
    #[serde(default)]
    description: String,
    policy: Policy,
    fields: Vec<Field>,
    #[serde(default)]
    form: FormSpec,
    view: Vec<ViewNode>,
    #[serde(default)]
    projection: BTreeMap<String, String>,
}

/// A loaded, checked template.
#[derive(Debug, Clone)]
pub struct Template {
    pub id: String,
    pub space: String,
    /// "Ad": "New ad", "Edit ad".
    pub name: String,
    /// A plain plural ("Ads"): "Your ads", "No ads yet", "Pick one of your ads".
    pub plural: String,
    pub description: String,
    pub policy: Policy,
    pub fields: Vec<Field>,
    pub form: FormSpec,
    pub view: Vec<ViewNode>,
    /// Output name → what it holds, in name order.
    pub projection: Vec<(String, Projected)>,
}

impl Template {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// The fields of a new document's form: `[form.new]`'s, else all.
    pub fn new_fields(&self) -> Vec<&Field> {
        match &self.form.new {
            Some(n) => n.fields.iter().filter_map(|f| self.field(f)).collect(),
            None => self.form_fields(),
        }
    }

    /// Fields in form order.
    pub fn form_fields(&self) -> Vec<&Field> {
        let mut out: Vec<&Field> = self
            .form
            .order
            .iter()
            .filter_map(|n| self.field(n))
            .collect();
        for f in &self.fields {
            if !out.iter().any(|o| o.name == f.name) {
                out.push(f);
            }
        }
        out
    }

    /// The first `title`-node field, else the first text field: a document's name in lists.
    pub fn title_field(&self) -> Option<&Field> {
        self.view
            .iter()
            .find(|n| n.node == NodeKind::Title)
            .and_then(|n| n.field.as_deref())
            .and_then(|f| self.field(f))
            .or_else(|| self.fields.iter().find(|f| f.kind.is_text()))
    }

    /// The first image field: a document's picture in lists.
    pub fn image_field(&self) -> Option<&Field> {
        self.fields.iter().find(|f| f.kind.is_image())
    }

    /// The lower-case name ("ad").
    pub fn noun(&self) -> String {
        self.name.to_lowercase()
    }

    fn check(&self, limits: &DocumentLimits) -> Result<(), String> {
        let name_ok = |s: &str| {
            !s.is_empty()
                && s.split('.').all(|p| {
                    !p.is_empty()
                        && p.split('-').all(|w| {
                            !w.is_empty()
                                && w.chars()
                                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                        })
                })
        };
        if !name_ok(&self.id) || !self.id.starts_with(&format!("{}.", self.space)) {
            return Err("the id must be `<space>.<name>` in lower-case words".into());
        }
        if self.fields.is_empty() || self.fields.len() > limits.fields_per_template as usize {
            return Err(format!(
                "1 to {} fields (limits.documents.fields_per_template)",
                limits.fields_per_template
            ));
        }
        if let Some(m) = self.policy.max_per_owner
            && m > limits.documents_per_owner
        {
            return Err("policy.max_per_owner exceeds limits.documents.documents_per_owner".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for f in &self.fields {
            let ident = !f.name.is_empty()
                && f.name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                && !matches!(f.name.as_str(), "id" | "version" | "template" | "close");
            if !ident || !seen.insert(f.name.clone()) {
                return Err(format!(
                    "field {:?}: names are unique lower-case words with _ (not id, version, template, close)",
                    f.name
                ));
            }
            let text_cap = if f.kind == FieldType::Markdown {
                limits.field_markdown_chars
            } else {
                limits.field_text_chars
            };
            if f.max_len.is_some_and(|m| m == 0 || m > text_cap)
                || f.min_len.is_some_and(|m| m > f.max_chars(limits))
            {
                return Err(format!("field {}: lengths outside the limits", f.name));
            }
            if f.kind.is_image() {
                if f.max_items
                    .is_some_and(|m| m == 0 || m > limits.field_items)
                    || f.min_images() > f.max_images(limits)
                {
                    return Err(format!("field {}: item counts outside the limits", f.name));
                }
            } else if f.min_items.is_some() || f.max_items.is_some() {
                return Err(format!(
                    "field {}: min_items/max_items are for images",
                    f.name
                ));
            }
            if f.kind == FieldType::Choice && f.options.is_empty() {
                return Err(format!("field {}: a choice needs options", f.name));
            }
            if f.kind != FieldType::Choice && !f.options.is_empty() {
                return Err(format!("field {}: options are for choices", f.name));
            }
            if let (Some(a), Some(b)) = (f.min, f.max)
                && a > b
            {
                return Err(format!("field {}: min > max", f.name));
            }
        }
        for n in &self.form.order {
            if self.field(n).is_none() {
                return Err(format!("form.order names an unknown field {n:?}"));
            }
        }
        if let Some(new) = &self.form.new {
            if let Some(n) = new.fields.iter().find(|n| self.field(n).is_none()) {
                return Err(format!("form.new.fields names an unknown field {n:?}"));
            }
            if let Some(f) = self
                .fields
                .iter()
                .find(|f| f.required && !new.fields.contains(&f.name))
            {
                return Err(format!(
                    "form.new.fields misses the required field {}",
                    f.name
                ));
            }
        }
        if let Some(p) = &self.form.preview {
            if p.island != "tile_preview" {
                return Err("form.preview.island must be tile_preview".into());
            }
            let image_ok = self.field(&p.image).is_some_and(|f| f.kind.is_image());
            let title_ok = self
                .field(&p.title)
                .is_some_and(|f| f.kind == FieldType::Text);
            let accent_ok = p
                .accent
                .as_deref()
                .is_none_or(|a| self.field(a).is_some_and(|f| f.kind == FieldType::Colour));
            if !(image_ok && title_ok && accent_ok) {
                return Err("form.preview names fields of the wrong type".into());
            }
        }
        for v in &self.view {
            let field = v.field.as_deref().map(|n| self.field(n));
            let ok = match v.node {
                NodeKind::Hero | NodeKind::Gallery => {
                    matches!(field, Some(Some(f)) if f.kind.is_image())
                }
                NodeKind::Title => matches!(field, Some(Some(f)) if f.kind == FieldType::Text),
                NodeKind::Text => matches!(
                    field,
                    Some(Some(f)) if matches!(f.kind, FieldType::Text | FieldType::LongText)
                ),
                NodeKind::Markdown => {
                    matches!(field, Some(Some(f)) if f.kind == FieldType::Markdown)
                }
                NodeKind::Link => matches!(field, Some(Some(f)) if f.kind == FieldType::Url),
                NodeKind::Contact => matches!(
                    field,
                    Some(Some(f)) if matches!(f.kind, FieldType::Text | FieldType::Email)
                ),
                NodeKind::Facts => {
                    field.is_none()
                        && !v.fields.is_empty()
                        && v.fields
                            .iter()
                            .all(|n| self.field(n).is_some_and(|f| !f.kind.is_image()))
                }
                NodeKind::Owner | NodeKind::Divider => field.is_none(),
            };
            if !ok {
                return Err(format!(
                    "view node {:?} names a field of the wrong type",
                    v.node
                ));
            }
        }
        for (name, p) in &self.projection {
            let f = self.field(p.field());
            let ok = match p {
                Projected::Field(_) => f.is_some_and(|f| !f.kind.is_image()),
                Projected::ImageAt(_, _) => f.is_some_and(|f| f.kind.is_image()),
                Projected::Plain(_) => f.is_some_and(|f| f.kind.is_text()),
            };
            if !ok || name.is_empty() {
                return Err(format!(
                    "projection {name:?} names a field of the wrong type"
                ));
            }
        }
        Ok(())
    }
}

/// Every template, by id.
#[derive(Debug, Clone, Default)]
pub struct Templates {
    by_id: BTreeMap<String, Template>,
}

impl Templates {
    /// Parses and checks the compiled-in files against `limits` and the known `spaces`.
    pub fn load(limits: &DocumentLimits) -> Result<Self, TemplateError> {
        Self::from_files(FILES, limits)
    }

    pub fn from_files(
        files: &[(&str, &str)],
        limits: &DocumentLimits,
    ) -> Result<Self, TemplateError> {
        let mut by_id = BTreeMap::new();
        for (file, text) in files {
            let t: TemplateFile = toml::from_str(text).map_err(|e| TemplateError::Parse {
                file: (*file).to_owned(),
                source: Box::new(e),
            })?;
            let mut projection = Vec::new();
            for (name, spec) in &t.projection {
                let p = Projected::parse(spec).ok_or_else(|| TemplateError::Invalid {
                    id: t.id.clone(),
                    message: format!("projection {name}: cannot read {spec:?}"),
                })?;
                projection.push((name.clone(), p));
            }
            let template = Template {
                id: t.id,
                space: t.space,
                name: t.name,
                plural: t.plural,
                description: t.description,
                policy: t.policy,
                fields: t.fields,
                form: t.form,
                view: t.view,
                projection,
            };
            if format!("{}.toml", template.id) != *file {
                return Err(TemplateError::Invalid {
                    id: template.id,
                    message: format!("must be in a file named after it, not {file}"),
                });
            }
            template
                .check(limits)
                .map_err(|message| TemplateError::Invalid {
                    id: template.id.clone(),
                    message,
                })?;
            if by_id.insert(template.id.clone(), template).is_some() {
                return Err(TemplateError::Invalid {
                    id: (*file).to_owned(),
                    message: "defined twice".into(),
                });
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn limits() -> DocumentLimits {
        Config::defaults().unwrap().limits.documents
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
        let ad = t.get("tiles.ad").unwrap();
        assert_eq!(ad.policy.read, Read::Public);
        assert_eq!(ad.title_field().unwrap().name, "title");
        assert_eq!(ad.image_field().unwrap().name, "images");
        assert_eq!(ad.form_fields()[0].name, "images");
        assert_eq!(
            ad.projection,
            vec![
                ("accent".into(), Projected::Field("accent".into())),
                ("tile_image".into(), Projected::ImageAt("images".into(), 0)),
                ("title".into(), Projected::Field("title".into())),
            ]
        );
        let body = t.get("todos.task-body").unwrap();
        assert_eq!(body.policy.create, Create::App);
        assert_eq!(
            body.projection,
            vec![
                ("body".into(), Projected::Field("body".into())),
                ("text".into(), Projected::Plain("body".into())),
            ]
        );
        // Messaging renders the wording itself, so every field is projected as written.
        let copy = t.get("messaging.copy").unwrap();
        assert_eq!(copy.policy.create, Create::Editor);
        assert_eq!(copy.policy.publish, Publish::OnSave);
        let mut projected: Vec<_> = copy
            .projection
            .iter()
            .map(|(n, p)| (n.as_str(), p.clone()))
            .collect();
        projected.sort_by(|a, b| a.0.cmp(b.0));
        let mut fields: Vec<_> = copy
            .fields
            .iter()
            .map(|f| (f.name.as_str(), Projected::Field(f.name.clone())))
            .collect();
        fields.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(projected, fields);
    }

    #[test]
    fn bad_templates_are_refused() {
        let base = r#"
id = "tiles.x"
space = "tiles"
name = "X"
plural = "Xs"
[policy]
create = "member"
read = "public"
publish = "on_save"
[[fields]]
name = "title"
type = "text"
label = "Title"
"#;
        let ok = format!("{base}[[view]]\nnode = \"title\"\nfield = \"title\"\n");
        assert!(Templates::from_files(&[("tiles.x.toml", &ok)], &limits()).is_ok());
        // Wrong file name, view of the wrong type, unknown projection field, too long a field.
        assert!(Templates::from_files(&[("other.toml", &ok)], &limits()).is_err());
        let bad_view = format!("{base}[[view]]\nnode = \"hero\"\nfield = \"title\"\n");
        assert!(Templates::from_files(&[("tiles.x.toml", &bad_view)], &limits()).is_err());
        let bad_proj = format!("{ok}[projection]\nx = \"nope\"\n");
        assert!(Templates::from_files(&[("tiles.x.toml", &bad_proj)], &limits()).is_err());
        let long = ok.replace("label = \"Title\"", "label = \"Title\"\nmax_len = 99999999");
        assert!(Templates::from_files(&[("tiles.x.toml", &long)], &limits()).is_err());
        let unknown = ok.replace("label = \"Title\"", "label = \"Title\"\ncolour = 1");
        assert!(Templates::from_files(&[("tiles.x.toml", &unknown)], &limits()).is_err());
    }

    #[test]
    fn a_new_document_may_ask_for_less() {
        let all = Templates::load(&limits()).unwrap();
        let ad = all.get("tiles.ad").unwrap();
        let names = |f: Vec<&Field>| f.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(ad.new_fields()), ["images", "title", "link_url"]);
        assert!(names(ad.form_fields()).contains(&"description".to_owned()));
        // It must ask for what is required, and only for what there is.
        let ad = include_str!("../../templates/tiles.ad.toml");
        for fields in ["[\"images\"]", "[\"images\", \"title\", \"nope\"]"] {
            let bad = ad.replace("[\"images\", \"title\", \"link_url\"]", fields);
            assert_ne!(bad, ad);
            assert!(Templates::from_files(&[("tiles.ad.toml", &bad)], &limits()).is_err());
        }
    }

    #[test]
    fn projections_parse() {
        assert_eq!(
            Projected::parse("title"),
            Some(Projected::Field("title".into()))
        );
        assert_eq!(
            Projected::parse("images[0]"),
            Some(Projected::ImageAt("images".into(), 0))
        );
        assert_eq!(
            Projected::parse("plain( body )"),
            Some(Projected::Plain("body".into()))
        );
        assert_eq!(Projected::parse("images[x]"), None);
    }
}
