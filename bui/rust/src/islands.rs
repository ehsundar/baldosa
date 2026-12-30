//! Native islands (`bui/docs/server-driven-ui.md` §4.2): hand-written per platform, embedded in BUI
//! documents with a typed prop schema and a mandatory core `fallback`.

use std::{fmt, str::FromStr};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    actions::Action,
    components::Component,
    values::{Colour, Icon},
};

/// `{"type": "native", "island": …, "props": {…}, "fallback": {…}}`.
///
/// A client that does not implement `island` (or does not know it) renders `fallback`. The server also
/// replaces islands the client did not declare in `Baldosa-Islands` with their fallback before sending
/// ([`crate::Screen::for_client`]). A fallback must contain only core components (no `native`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Native {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(flatten)]
    pub island: Island,
    pub fallback: Box<Component>,
}

/// An island and its props: `"island"` names it, `"props"` carries its documented prop schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "island", content = "props", rename_all = "snake_case")]
pub enum Island {
    /// Renders a tile exactly as the grid does (same renderer), e.g. in the listing editor.
    TilePreview(TilePreviewProps),
    /// Ordered image list: pick → square crop → direct upload → wait for processing; reorder
    /// (first = tile). Writes the ordered image ids into the enclosing form under `name`.
    ImageUpload(ImageUploadProps),
    /// Native colour picker; writes `#RRGGBB` into the enclosing form under `name`.
    ColourPicker(ColourPickerProps),
    /// Platform sign-in buttons.
    SignIn(SignInProps),
    /// Mini-map centred on a tile with a "jump to tile" action (`grid_focus`).
    GridLocator(GridLocatorProps),
    /// Rich text over Markdown, with blocks of the app's own; writes the Markdown into the enclosing form
    /// under `name`. Every web app has it.
    Editor(EditorProps),
    /// Plays a private recording, fetched as the signed-in person. Every web app has it.
    Audio(AudioProps),
}

impl Island {
    pub fn kind(&self) -> IslandKind {
        match self {
            Self::TilePreview(_) => IslandKind::TilePreview,
            Self::ImageUpload(_) => IslandKind::ImageUpload,
            Self::ColourPicker(_) => IslandKind::ColourPicker,
            Self::SignIn(_) => IslandKind::SignIn,
            Self::GridLocator(_) => IslandKind::GridLocator,
            Self::Editor(_) => IslandKind::Editor,
            Self::Audio(_) => IslandKind::Audio,
        }
    }

    /// The form field this island writes, if it is an input.
    pub fn input_name(&self) -> Option<&str> {
        match self {
            Self::ImageUpload(p) => Some(&p.name),
            Self::ColourPicker(p) => Some(&p.name),
            Self::Editor(p) => Some(&p.name),
            _ => None,
        }
    }
}

/// Island names, as sent in `Baldosa-Islands`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IslandKind {
    TilePreview,
    ImageUpload,
    ColourPicker,
    SignIn,
    GridLocator,
    Editor,
    Audio,
}

impl IslandKind {
    pub const ALL: [IslandKind; 7] = [
        IslandKind::TilePreview,
        IslandKind::ImageUpload,
        IslandKind::ColourPicker,
        IslandKind::SignIn,
        IslandKind::GridLocator,
        IslandKind::Editor,
        IslandKind::Audio,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TilePreview => "tile_preview",
            Self::ImageUpload => "image_upload",
            Self::ColourPicker => "colour_picker",
            Self::SignIn => "sign_in",
            Self::GridLocator => "grid_locator",
            Self::Editor => "editor",
            Self::Audio => "audio",
        }
    }
}

impl fmt::Display for IslandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An island name this server does not know.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown island {0:?}")]
pub struct UnknownIsland(pub String);

impl FromStr for IslandKind {
    type Err = UnknownIsland;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| UnknownIsland(s.to_owned()))
    }
}

/// Props of `tile_preview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TilePreviewProps {
    /// Accent colour, drawn when no image is loaded and at colour-only zoom.
    pub accent_color: Colour,
    /// The tile picture (largest variant the client wants; it may pick smaller ones from the same
    /// listing document).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    /// Accessible description, e.g. the listing title.
    pub alt: String,
    /// When `true` and inside a form that also has `image_upload` / `colour_picker`, the preview follows
    /// their current values (first image, chosen colour) before the form is saved.
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub live: bool,
}

/// Props of `image_upload`. Limits come from `[limits.images]`, never from client constants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageUploadProps {
    /// Form field the ordered image ids are written to.
    pub name: String,
    pub label: String,
    /// Current image ids, in order (`[0]` = tile). Thumbnails come from `GET /v1/media/images/{id}`.
    #[serde(default)]
    pub value: Vec<String>,
    /// Fewest images the form accepts (a listing needs 1).
    #[serde(default)]
    pub min: u32,
    /// Most images (`limits.images.per_listing`).
    pub max: u32,
    /// Smallest accepted square crop, in source pixels (`limits.images.min_crop_px`).
    pub min_crop_px: u32,
    /// Largest accepted original file, in bytes (`limits.images.max_original_bytes`).
    pub max_bytes: u64,
    /// Accepted MIME types (`limits.images.accepted_content_types`).
    pub accepted_types: Vec<String>,
}

/// Props of `colour_picker`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ColourPickerProps {
    /// Form field the `#RRGGBB` value is written to.
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Colour>,
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub required: bool,
}

/// Sign-in providers the `sign_in` island may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SignInProvider {
    Google,
    /// A link by email (BUI 1.8, ADR-0069).
    Email,
}

/// Props of `sign_in`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInProps {
    /// Providers to offer, in order. Unknown providers are skipped by clients.
    pub providers: Vec<SignInProvider>,
    /// Run after a successful sign-in (e.g. `navigate` back to where the user was); visible screens are
    /// refetched either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<Box<Action>>,
}

/// Props of `grid_locator`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GridLocatorProps {
    pub x: i32,
    pub y: i32,
}

/// Lines of the `text_area` standing in for an `editor` that names none.
pub(crate) const EDITOR_FALLBACK_LINES: u32 = 10;

/// Props of `editor`: what people may write, and how it looks and saves. The value is Markdown; a block
/// of the app's own is a fenced block whose info string is its `type` and whose body is a JSON object of
/// its fields (`bui/docs/editor.md`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditorProps {
    /// Form field the Markdown is written to.
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub required: bool,
    /// Most characters (Unicode code points) of the Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_len: Option<u32>,
    /// Height to start with, in lines of text; it grows with the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    #[serde(default, skip_serializing_if = "is_field")]
    pub look: EditorLook,
    /// The formatting offered, in this order; every tool when empty. Formatting already in `value` is kept
    /// even when its tool is not offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<EditorTool>,
    /// Blocks of the app's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<EditorBlock>,
    /// Picture uploads; without it the `image` tool takes an address only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<EditorImages>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autosave: Option<EditorAutosave>,
}

fn is_field(l: &EditorLook) -> bool {
    *l == EditorLook::Field
}

/// How an `editor` sits on the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditorLook {
    /// A framed input among others.
    #[default]
    Field,
    /// The screen's main content: no frame, and the toolbar stays in view.
    Page,
}

/// Formatting an `editor` can offer. Clients skip tools they do not know.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EditorTool {
    /// Headings and subheadings.
    Heading,
    Bold,
    Italic,
    Strike,
    /// Code inside a line.
    Code,
    Link,
    BulletList,
    OrderedList,
    Quote,
    CodeBlock,
    Image,
    Divider,
}

impl EditorTool {
    pub const ALL: [Self; 12] = [
        Self::Heading,
        Self::Bold,
        Self::Italic,
        Self::Strike,
        Self::Code,
        Self::Link,
        Self::BulletList,
        Self::OrderedList,
        Self::Quote,
        Self::CodeBlock,
        Self::Image,
        Self::Divider,
    ];
}

/// A block of the app's own: a card in the text, edited in a small form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditorBlock {
    /// The fence's info string: lower-case words joined by `-` or `_`.
    #[serde(rename = "type")]
    pub kind: String,
    /// What people call it, e.g. `Tags`.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    /// Its form; the first field is also the card's title.
    pub fields: Vec<EditorField>,
}

/// One field of an [`EditorBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditorField {
    /// Its key in the block's JSON.
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub kind: EditorFieldKind,
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub required: bool,
    /// Most characters; of one item, for a `list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_len: Option<u32>,
    /// Most items of a `list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

/// What an [`EditorField`] holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditorFieldKind {
    /// One line of plain text.
    #[default]
    Text,
    /// Plain text of several lines.
    LongText,
    /// Markdown, in an editor of its own without blocks.
    Markdown,
    /// Short texts, one per line: a JSON array of strings.
    List,
    /// A BUI component as JSON, drawn in the card.
    Component,
}

/// Picture uploads of an `editor` (`media/docs/media-pipeline.md`): the same three calls as
/// `image_upload`, asking for the picture's own shape instead of a square.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditorImages {
    /// The app's media API, `/v1/media` (relative to its API).
    pub endpoint: String,
    /// Largest file, in bytes.
    pub max_bytes: u64,
    /// Accepted MIME types.
    pub accepted_types: Vec<String>,
}

/// Saving while people write: the client submits the enclosing form's values to `action_id`. The answer's
/// `values` update the form (a new `version`), and nothing else on the screen moves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EditorAutosave {
    pub action_id: String,
    /// How long people pause before it saves, in milliseconds.
    pub delay_ms: u32,
}

/// Props of `audio`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AudioProps {
    /// A path of the app's API that answers with the file, e.g. `/v1/memos/0193…`.
    pub src: String,
    /// What it is, e.g. `24 Dec, 14:05 (12 s)`.
    pub label: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Banner, Tone};
    use serde_json::json;

    #[test]
    fn island_flattens_into_the_native_component() {
        let n = Native {
            id: None,
            island: Island::GridLocator(GridLocatorProps { x: 1, y: -2 }),
            fallback: Box::new(Component::Banner(Banner {
                id: None,
                tone: Tone::Info,
                title: None,
                text: "Tile 1, -2".into(),
                button: None,
            })),
        };
        let v = serde_json::to_value(Component::Native(n.clone())).unwrap();
        assert_eq!(
            v,
            json!({
                "type": "native", "island": "grid_locator", "props": { "x": 1, "y": -2 },
                "fallback": { "type": "banner", "tone": "info", "text": "Tile 1, -2" }
            })
        );
        assert_eq!(
            serde_json::from_value::<Component>(v).unwrap(),
            Component::Native(n)
        );
    }

    #[test]
    fn island_names_round_trip() {
        for k in IslandKind::ALL {
            assert_eq!(k.as_str().parse::<IslandKind>().unwrap(), k);
        }
        assert!("purchase".parse::<IslandKind>().is_err());
    }
}
