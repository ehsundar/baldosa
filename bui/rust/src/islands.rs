//! Native islands (`bui/docs/server-driven-ui.md` §4.2): hand-written per platform, embedded in BUI
//! documents with a typed prop schema and a mandatory core `fallback`.

use std::{fmt, str::FromStr};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{actions::Action, components::Component, values::Colour};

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
            Self::Audio(_) => IslandKind::Audio,
        }
    }

    /// The form field this island writes, if it is an input.
    pub fn input_name(&self) -> Option<&str> {
        match self {
            Self::ImageUpload(p) => Some(&p.name),
            Self::ColourPicker(p) => Some(&p.name),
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
    Audio,
}

impl IslandKind {
    pub const ALL: [IslandKind; 6] = [
        IslandKind::TilePreview,
        IslandKind::ImageUpload,
        IslandKind::ColourPicker,
        IslandKind::SignIn,
        IslandKind::GridLocator,
        IslandKind::Audio,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TilePreview => "tile_preview",
            Self::ImageUpload => "image_upload",
            Self::ColourPicker => "colour_picker",
            Self::SignIn => "sign_in",
            Self::GridLocator => "grid_locator",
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
