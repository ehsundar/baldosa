//! Small value types shared by components, actions and results: colours, invalidation keys, icons,
//! form values and typed display values (`bui/docs/server-driven-ui.md` §7, §8, §11).

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A `#RRGGBB` colour. The only colours BUI carries are content (tile accents, swatches), never styling.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Colour(#[schemars(regex(pattern = r"^#[0-9A-Fa-f]{6}$"))] pub String);

impl Colour {
    /// `Some` when `s` is `#RRGGBB` (either case).
    pub fn parse(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        (b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit))
            .then(|| Self(s.to_owned()))
    }

    pub fn is_valid(&self) -> bool {
        Self::parse(&self.0).is_some()
    }
}

impl fmt::Display for Colour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An invalidation key (§8) such as `wallet`, `me`, `tile:3:-4`, `chunk:0:-1`, `admin:vouchers`.
///
/// Grammar: one or more `:`-separated segments; the first is `[a-z_]+`, the rest `[a-z0-9_-]+`
/// (so negative coordinates and UUIDs fit). Keys match by exact string equality.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct Key(#[schemars(regex(pattern = r"^[a-z_]+(:[a-z0-9_-]+)*$"))] pub String);

impl Key {
    /// `Some` when `s` follows the key grammar.
    pub fn parse(s: &str) -> Option<Self> {
        let mut segments = s.split(':');
        let first = segments.next()?;
        let first_ok =
            !first.is_empty() && first.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
        let rest_ok = segments.all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        });
        (first_ok && rest_ok).then(|| Self(s.to_owned()))
    }

    pub fn is_valid(&self) -> bool {
        Self::parse(&self.0).is_some()
    }

    /// The signed-in member's wallet (balance, history).
    pub fn wallet() -> Self {
        Self("wallet".into())
    }

    /// The signed-in member's profile and sessions.
    pub fn me() -> Self {
        Self("me".into())
    }

    /// Everything shown for tile `(x, y)`.
    pub fn tile(x: i32, y: i32) -> Self {
        Self(format!("tile:{x}:{y}"))
    }

    /// Grid chunk `(cx, cy)`: the native grid refetches it.
    pub fn chunk(cx: i32, cy: i32) -> Self {
        Self(format!("chunk:{cx}:{cy}"))
    }

    /// A listing, by id (hyphenated UUID, lower case).
    pub fn listing(id: impl fmt::Display) -> Self {
        Self(format!("listing:{}", id.to_string().to_ascii_lowercase()))
    }

    /// An admin area, e.g. `admin:vouchers`.
    pub fn admin(area: &str) -> Self {
        Self(format!("admin:{area}"))
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The shared icon set, named by semantic keys (§7). iOS maps them to SF Symbols, web to an SVG sprite.
/// An icon name a client does not know renders as no icon (labels always stay visible or spoken).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Add,
    Admin,
    Back,
    Calendar,
    Check,
    ChevronRight,
    Clock,
    Close,
    Coin,
    Colour,
    Copy,
    Delete,
    Edit,
    Error,
    External,
    Flag,
    Gift,
    Grid,
    Hide,
    History,
    Image,
    Info,
    Link,
    Location,
    Lock,
    Mail,
    Menu,
    Phone,
    Refresh,
    Search,
    Settings,
    Share,
    Show,
    SignIn,
    SignOut,
    Ticket,
    User,
    Wallet,
    Warning,
    // BUI 1.1 (older clients render no icon for these, §9).
    Archive,
    Filter,
    Folder,
    Inbox,
    More,
    Star,
    Tag,
    Undo,
    // BUI 1.3.
    Print,
}

impl Icon {
    /// Every icon, in declaration order (used by the gallery and fixtures).
    pub const ALL: [Icon; 48] = [
        Icon::Add,
        Icon::Admin,
        Icon::Back,
        Icon::Calendar,
        Icon::Check,
        Icon::ChevronRight,
        Icon::Clock,
        Icon::Close,
        Icon::Coin,
        Icon::Colour,
        Icon::Copy,
        Icon::Delete,
        Icon::Edit,
        Icon::Error,
        Icon::External,
        Icon::Flag,
        Icon::Gift,
        Icon::Grid,
        Icon::Hide,
        Icon::History,
        Icon::Image,
        Icon::Info,
        Icon::Link,
        Icon::Location,
        Icon::Lock,
        Icon::Mail,
        Icon::Menu,
        Icon::Phone,
        Icon::Refresh,
        Icon::Search,
        Icon::Settings,
        Icon::Share,
        Icon::Show,
        Icon::SignIn,
        Icon::SignOut,
        Icon::Ticket,
        Icon::User,
        Icon::Wallet,
        Icon::Warning,
        Icon::Archive,
        Icon::Filter,
        Icon::Folder,
        Icon::Inbox,
        Icon::More,
        Icon::Star,
        Icon::Tag,
        Icon::Undo,
        Icon::Print,
    ];
}

/// A form value as sent to `/v1/ui/actions/{id}` (§5: a flat JSON object keyed by input `name`) and as
/// carried by `hidden` inputs, `submit.extra` and `call.params`.
///
/// Inputs produce: `text_field`, `text_area`, `choice`, `colour_picker` → string; `toggle` → boolean;
/// `stepper` → integer; `image_upload` → array of strings; `hidden` → its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FormValue {
    Bool(bool),
    Integer(i64),
    Text(String),
    List(Vec<String>),
}

impl From<&str> for FormValue {
    fn from(s: &str) -> Self {
        Self::Text(s.to_owned())
    }
}

impl From<String> for FormValue {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

impl From<bool> for FormValue {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<i64> for FormValue {
    fn from(n: i64) -> Self {
        Self::Integer(n)
    }
}

impl From<i32> for FormValue {
    fn from(n: i32) -> Self {
        Self::Integer(n.into())
    }
}

impl From<u32> for FormValue {
    fn from(n: u32) -> Self {
        Self::Integer(n.into())
    }
}

impl From<Vec<String>> for FormValue {
    fn from(v: Vec<String>) -> Self {
        Self::List(v)
    }
}

/// How a `datetime` display value is formatted by the client's locale APIs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DateStyle {
    /// Date only, e.g. "24 Dec 2026".
    Date,
    /// Date and time, e.g. "24 Dec 2026, 14:05".
    #[default]
    DateTime,
    /// Relative to now, e.g. "in 3 days", "2 hours ago".
    Relative,
    /// BUI 1.9: the time of day, e.g. "14:05". Older clients show the date as well.
    Time,
}

/// A typed value inside `key_value` (§11): each client formats it with native locale APIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DisplayValue {
    /// Plain text, shown as is.
    Text { value: String },
    /// An integer, formatted with locale grouping.
    Number { value: i64 },
    /// A coin amount, formatted like `coin_amount` (the theme's noun for coins).
    Coins { value: i64 },
    /// An instant, RFC 3339 in UTC (e.g. `2026-12-24T00:00:00Z`), shown in the device time zone.
    Datetime {
        value: String,
        #[serde(default)]
        style: DateStyle,
    },
    /// A `#RRGGBB` colour, shown as a small swatch with its hex code.
    Colour { value: Colour },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn colours_must_be_hash_and_six_hex_digits() {
        assert!(Colour::parse("#a1B2c3").is_some());
        for bad in ["a1b2c3", "#a1b2c", "#a1b2c3d", "#g1b2c3", "", "#"] {
            assert!(Colour::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn keys_follow_the_grammar() {
        for good in [
            "wallet",
            "tile:3:-4",
            "chunk:0:-1",
            "admin:vouchers",
            "listing:0193-ab",
        ] {
            assert!(Key::parse(good).is_some(), "{good}");
        }
        for bad in [
            "",
            "Wallet",
            "tile:",
            ":x",
            "tile::1",
            "tile:3,-4",
            "1abc",
            "a b",
        ] {
            assert!(Key::parse(bad).is_none(), "{bad}");
        }
        assert_eq!(Key::tile(3, -4).0, "tile:3:-4");
        assert_eq!(Key::chunk(0, -1).0, "chunk:0:-1");
        assert!(Key::listing("0193AB-CD").is_valid());
        assert!(Key::admin("vouchers").is_valid());
    }

    #[test]
    fn form_values_are_untagged_json() {
        let v: Vec<FormValue> = serde_json::from_value(json!([true, 3, "x", ["a", "b"]])).unwrap();
        assert_eq!(
            v,
            vec![
                FormValue::Bool(true),
                FormValue::Integer(3),
                FormValue::Text("x".into()),
                FormValue::List(vec!["a".into(), "b".into()])
            ]
        );
    }

    #[test]
    fn display_values_are_tagged() {
        let v = DisplayValue::Datetime {
            value: "2026-12-24T00:00:00Z".into(),
            style: DateStyle::Date,
        };
        assert_eq!(
            serde_json::to_value(&v).unwrap(),
            json!({ "type": "datetime", "value": "2026-12-24T00:00:00Z", "style": "date" })
        );
    }

    #[test]
    fn icon_list_is_complete() {
        let schema = schemars::schema_for!(Icon);
        let names = serde_json::to_value(&schema).unwrap()["enum"].clone();
        assert_eq!(names.as_array().unwrap().len(), Icon::ALL.len());
    }
}
