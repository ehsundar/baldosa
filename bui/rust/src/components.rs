//! BUI 1.0 components (`bui/docs/server-driven-ui.md` §4.2).
//!
//! Every component is a JSON object with a `type` discriminator, an optional `id` and type-specific
//! props. Layout is semantic: no positions, no pixel sizes. Optional props are omitted when unset;
//! `false` booleans and empty lists are omitted; enum props with a default are always written.
//!
//! Forward compatibility (§9 rule 3): a client that meets a component `type` it does not know renders
//! the object's `fallback` component when present, otherwise a small native "Update the app to see
//! this." placeholder. Unknown props are ignored; unknown enum values fall back to the prop's default
//! (or, where there is none, the first value listed in the schema).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    actions::{Action, is_false},
    islands::Native,
    values::{Colour, DisplayValue, FormValue, Icon},
};

/// A BUI component, discriminated by `type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Component {
    // --- Layout -------------------------------------------------------------------------------
    /// Children stacked vertically (`VStack` / flex column).
    #[serde(rename = "vstack")]
    VStack(Stack),
    /// Children stacked horizontally (`HStack` / flex row). With `wrap` (BUI 1.3) children flow onto
    /// new lines; without it they wrap only if the client's native control does (the web's does).
    #[serde(rename = "hstack")]
    HStack(Stack),
    /// Titled group with optional footer text (`Section` / `<section>`).
    Section(Section),
    /// Vertical list of rows with optional pagination.
    List(List),
    /// One row: leading visual, title, subtitle, trailing value, optional action.
    Row(Row),
    /// Flexible empty space along the enclosing stack's axis.
    Spacer(Spacer),
    /// A thin separator.
    Divider(Divider),
    /// Visually grouped content (rounded material background / `<article>`).
    Card(Card),

    // --- Content ------------------------------------------------------------------------------
    /// Plain text with a semantic style and tone.
    Text(Text),
    /// Inline spans with bold, italic and links: structured data, never parsed markup.
    RichText(RichText),
    /// A picture from a URL.
    Image(Image),
    /// Short label with a tone.
    Badge(Badge),
    /// User picture, or initials from `name`.
    Avatar(Avatar),
    /// Label + typed value pairs, e.g. "Rented until · 24 Dec".
    KeyValue(KeyValue),
    /// An amount formatted with the theme's noun for coins: the one place coins are formatted.
    CoinAmount(CoinAmount),
    /// Shows a `#RRGGBB` colour.
    ColourSwatch(ColourSwatch),
    /// Icon, title, message and optional button for "nothing here".
    EmptyState(EmptyState),
    /// Info / positive / warning / danger notice with optional button.
    Banner(Banner),

    // --- Inputs (only inside a form) ----------------------------------------------------------
    /// Single-line text input.
    TextField(TextField),
    /// Multi-line text input.
    TextArea(TextArea),
    /// One of several options.
    Choice(Choice),
    /// On / off switch.
    Toggle(Toggle),
    /// Integer with − / + buttons.
    Stepper(Stepper),
    /// Value sent with the form but not shown.
    Hidden(Hidden),

    // --- Interactive --------------------------------------------------------------------------
    /// A button running an action, optionally after a confirmation dialog.
    Button(Button),
    /// Toolbar-style button showing only an icon (its `label` is the accessible name).
    IconButton(IconButton),
    /// Inline navigation or external link.
    Link(Link),
    /// Groups inputs; their values are submitted by `submit` actions targeting it.
    Form(Form),

    // --- BUI 1.1 ------------------------------------------------------------------------------
    /// A compact menu of actions behind one button (the `⋯` of a row or a toolbar). BUI 1.1: older
    /// clients get its items as plain buttons ([`crate::screen::adapt`]).
    Menu(Menu),

    // --- BUI 1.2 ------------------------------------------------------------------------------
    /// Another screen's `body`, fetched from the same API and drawn in place (content from the CMS
    /// through a `/pages/` mount, ADR-0021). BUI 1.2: older clients get its `fallback`.
    Embed(Embed),

    // --- BUI 1.4 ------------------------------------------------------------------------------
    /// How far along something is, as a bar or a ring (a timer, a goal). BUI 1.4: older clients get
    /// its label and caption as a `text` ([`crate::screen::adapt`]).
    Progress(Progress),

    // --- BUI 1.6 ------------------------------------------------------------------------------
    /// Squares that stand for something: a day, a person, one per cent. BUI 1.6: older clients get the
    /// `label` as a `text` ([`crate::screen::adapt`]).
    Squares(Squares),
    /// Up to three numbers side by side, each with what it counts. BUI 1.6: older clients get a `text`.
    Stats(Stats),
    /// A column of squares per day. BUI 1.6: older clients get a `text` with the sum.
    DayChart(DayChart),

    // --- BUI 1.7 ------------------------------------------------------------------------------
    /// Pictures with their names, three to a line, each leading somewhere. BUI 1.7: older clients get a
    /// `list`.
    Pictures(Pictures),

    // --- BUI 1.9 ------------------------------------------------------------------------------
    /// How strong something is right now, such as a voice, as a row of columns. BUI 1.9: older clients
    /// get a `progress`.
    Meter(Meter),
    /// What was said: lines with their times, and the words that may still change. BUI 1.9: older
    /// clients get a `text`.
    Transcript(Transcript),

    // --- Native islands -----------------------------------------------------------------------
    /// A hand-written native piece with a mandatory core fallback.
    Native(Native),
}

impl Component {
    /// The JSON `type` of this component.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::VStack(_) => "vstack",
            Self::HStack(_) => "hstack",
            Self::Section(_) => "section",
            Self::List(_) => "list",
            Self::Row(_) => "row",
            Self::Spacer(_) => "spacer",
            Self::Divider(_) => "divider",
            Self::Card(_) => "card",
            Self::Text(_) => "text",
            Self::RichText(_) => "rich_text",
            Self::Image(_) => "image",
            Self::Badge(_) => "badge",
            Self::Avatar(_) => "avatar",
            Self::KeyValue(_) => "key_value",
            Self::CoinAmount(_) => "coin_amount",
            Self::ColourSwatch(_) => "colour_swatch",
            Self::EmptyState(_) => "empty_state",
            Self::Banner(_) => "banner",
            Self::TextField(_) => "text_field",
            Self::TextArea(_) => "text_area",
            Self::Choice(_) => "choice",
            Self::Toggle(_) => "toggle",
            Self::Stepper(_) => "stepper",
            Self::Hidden(_) => "hidden",
            Self::Button(_) => "button",
            Self::IconButton(_) => "icon_button",
            Self::Link(_) => "link",
            Self::Form(_) => "form",
            Self::Menu(_) => "menu",
            Self::Embed(_) => "embed",
            Self::Progress(_) => "progress",
            Self::Squares(_) => "squares",
            Self::Stats(_) => "stats",
            Self::DayChart(_) => "day_chart",
            Self::Pictures(_) => "pictures",
            Self::Meter(_) => "meter",
            Self::Transcript(_) => "transcript",
            Self::Native(_) => "native",
        }
    }

    /// The component's `id`, if any.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::VStack(c) | Self::HStack(c) => c.id.as_deref(),
            Self::Section(c) => c.id.as_deref(),
            Self::List(c) => c.id.as_deref(),
            Self::Row(c) => c.id.as_deref(),
            Self::Spacer(c) => c.id.as_deref(),
            Self::Divider(c) => c.id.as_deref(),
            Self::Card(c) => c.id.as_deref(),
            Self::Text(c) => c.id.as_deref(),
            Self::RichText(c) => c.id.as_deref(),
            Self::Image(c) => c.id.as_deref(),
            Self::Badge(c) => c.id.as_deref(),
            Self::Avatar(c) => c.id.as_deref(),
            Self::KeyValue(c) => c.id.as_deref(),
            Self::CoinAmount(c) => c.id.as_deref(),
            Self::ColourSwatch(c) => c.id.as_deref(),
            Self::EmptyState(c) => c.id.as_deref(),
            Self::Banner(c) => c.id.as_deref(),
            Self::TextField(c) => c.id.as_deref(),
            Self::TextArea(c) => c.id.as_deref(),
            Self::Choice(c) => c.id.as_deref(),
            Self::Toggle(c) => c.id.as_deref(),
            Self::Stepper(c) => c.id.as_deref(),
            Self::Hidden(c) => c.id.as_deref(),
            Self::Button(c) => c.id.as_deref(),
            Self::IconButton(c) => c.id.as_deref(),
            Self::Link(c) => c.id.as_deref(),
            Self::Form(c) => Some(&c.id),
            Self::Menu(c) => c.id.as_deref(),
            Self::Embed(c) => c.id.as_deref(),
            Self::Progress(c) => c.id.as_deref(),
            Self::Squares(c) => c.id.as_deref(),
            Self::Stats(c) => c.id.as_deref(),
            Self::DayChart(c) => c.id.as_deref(),
            Self::Pictures(c) => c.id.as_deref(),
            Self::Meter(c) => c.id.as_deref(),
            Self::Transcript(c) => c.id.as_deref(),
            Self::Native(c) => c.id.as_deref(),
        }
    }

    /// The form field name, for inputs and input islands.
    pub fn input_name(&self) -> Option<&str> {
        match self {
            Self::TextField(c) => Some(&c.name),
            Self::TextArea(c) => Some(&c.name),
            Self::Choice(c) => Some(&c.name),
            Self::Toggle(c) => Some(&c.name),
            Self::Stepper(c) => Some(&c.name),
            Self::Hidden(c) => Some(&c.name),
            Self::Native(n) => n.island.input_name(),
            _ => None,
        }
    }

    /// Direct child components (stack / section / card / form children, a list's `empty` component,
    /// what a choice's options show, an island's fallback). Rows inside a list and buttons inside banners are not components.
    pub fn children(&self) -> Vec<&Component> {
        match self {
            Self::VStack(c) | Self::HStack(c) => c.children.iter().collect(),
            Self::Section(c) => c.children.iter().collect(),
            Self::Card(c) => c.children.iter().collect(),
            Self::Form(c) => c.children.iter().collect(),
            Self::List(c) => c.empty.iter().map(AsRef::as_ref).collect(),
            Self::Choice(c) => c.options.iter().flat_map(|o| &o.shows).collect(),
            Self::Native(n) => vec![&n.fallback],
            Self::Embed(e) => vec![&e.fallback],
            _ => Vec::new(),
        }
    }

    /// Mutable access to the same children as [`Component::children`].
    pub fn children_mut(&mut self) -> Vec<&mut Component> {
        match self {
            Self::VStack(c) | Self::HStack(c) => c.children.iter_mut().collect(),
            Self::Section(c) => c.children.iter_mut().collect(),
            Self::Card(c) => c.children.iter_mut().collect(),
            Self::Form(c) => c.children.iter_mut().collect(),
            Self::List(c) => c.empty.iter_mut().map(AsMut::as_mut).collect(),
            Self::Choice(c) => c.options.iter_mut().flat_map(|o| &mut o.shows).collect(),
            Self::Native(n) => vec![&mut n.fallback],
            Self::Embed(e) => vec![&mut e.fallback],
            _ => Vec::new(),
        }
    }

    /// Core components (§9 rule 5) are every BUI 1.0 component except native islands: frozen at 1.0
    /// and implemented by every client. Island fallbacks and the pre-built public screens use only these.
    pub fn is_core(&self) -> bool {
        !matches!(
            self,
            Self::Native(_)
                | Self::Menu(_)
                | Self::Embed(_)
                | Self::Progress(_)
                | Self::Squares(_)
                | Self::Stats(_)
                | Self::DayChart(_)
                | Self::Pictures(_)
                | Self::Meter(_)
                | Self::Transcript(_)
        )
    }
}

// --- Shared tokens ----------------------------------------------------------------------------

/// Spacing between stack children.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Spacing {
    None,
    Xs,
    S,
    #[default]
    M,
    L,
    Xl,
}

/// Cross-axis alignment of stack children.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Start,
    Centre,
    End,
}

/// Semantic text style; maps to Dynamic Type / the CSS type scale.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    /// The one sentence of a moment that matters. First in a screen without a title it is its title.
    Title,
    Headline,
    #[default]
    Body,
    Callout,
    Caption,
    Mono,
}

/// Text colour role.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextTone {
    #[default]
    Default,
    Secondary,
    Positive,
    Warning,
    Danger,
}

/// Tone of badges, banners and toasts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Neutral,
    Info,
    Positive,
    Warning,
    Danger,
}

// --- Layout -----------------------------------------------------------------------------------

/// `vstack` / `hstack`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stack {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub spacing: Spacing,
    #[serde(default)]
    pub align: Align,
    #[serde(default)]
    pub children: Vec<Component>,
    /// `hstack` only: children flow onto new lines when they do not fit (a row of badges). BUI 1.3;
    /// older clients ignore it.
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub wrap: bool,
}

/// `section`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Small explanatory text under the section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer: Option<String>,
    /// Only the title shows until somebody opens it; it needs a title. BUI 1.8: older clients show it open.
    #[serde(default, skip_serializing_if = "is_false")]
    pub folded: bool,
    #[serde(default)]
    pub children: Vec<Component>,
}

/// `list`: vertical rows with optional pagination.
///
/// Pagination: when `next` is set, the client fetches `GET /v1/ui/screens{next}` as the user nears the
/// end; the response is a screen whose first `list` with the same `id` supplies rows to append and the
/// following `next`. While loading, the client shows `placeholder_rows` skeleton rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct List {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub rows: Vec<Row>,
    /// Route of the next page, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Skeleton rows to show while the next page loads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_rows: Option<u32>,
    /// Shown instead of the list when `rows` is empty and there is no `next`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<Box<Component>>,
}

/// `row` (also the element type of `list.rows`, where it carries no `type`).
///
/// A row with an action is a button for assistive technology; a `navigate` action shows a disclosure
/// chevron, an `open_url` action an external-link mark.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Row {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading: Option<RowLeading>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing: Option<RowTrailing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// Overrides the accessible label derived from title and subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a11y_label: Option<String>,
    /// Small badges under the title, e.g. a task's labels. BUI 1.1; older clients ignore them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<Badge>,
    /// Indentation level for nested items (a sub-task), `0`–[`MAX_ROW_INDENT`]. BUI 1.1; older clients
    /// ignore it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub indent: u8,
}

/// The deepest `row.indent`.
pub const MAX_ROW_INDENT: u8 = 4;

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// What a row shows before its title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RowLeading {
    Icon {
        icon: Icon,
    },
    /// A small square picture. `large`: the row is about it (BUI 1.7: ignored by older clients).
    Image {
        url: String,
        alt: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        large: bool,
    },
    Avatar {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    Colour {
        colour: Colour,
    },
    /// A checkbox that runs `action` when toggled (ticking a task off, undoing it). The row's title is
    /// its accessible label; `tone` colours the box (a task's priority). BUI 1.1: older clients get a
    /// `check` icon when `checked`, else nothing.
    Check {
        checked: bool,
        action: Action,
        #[serde(default)]
        tone: Tone,
    },
}

/// What a row shows after its title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RowTrailing {
    Text {
        text: String,
        #[serde(default)]
        tone: TextTone,
    },
    /// A typed value (coins, dates, numbers…) formatted natively.
    Value { value: DisplayValue },
    Badge {
        text: String,
        #[serde(default)]
        tone: Tone,
    },
}

/// `spacer`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Spacer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// `divider`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Divider {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// `card`. With an `action`, the whole card is one button.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Card {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub children: Vec<Component>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    /// An edge in this colour around a card that needs somebody. BUI 1.7: ignored by older clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

// --- Content ----------------------------------------------------------------------------------

/// `text`. Always rendered as text: never parsed as markup. Wraps; never truncated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Text {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
    #[serde(default)]
    pub style: TextStyle,
    #[serde(default)]
    pub tone: TextTone,
}

/// `rich_text`: a list of spans, concatenated without separators.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RichText {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub spans: Vec<Span>,
    #[serde(default)]
    pub style: TextStyle,
    #[serde(default)]
    pub tone: TextTone,
}

/// A run of text inside `rich_text`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Span {
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    /// Crossed out (BUI 1.5).
    #[serde(default, skip_serializing_if = "is_false")]
    pub strike: bool,
    /// Fixed-width code (BUI 1.5).
    #[serde(default, skip_serializing_if = "is_false")]
    pub code: bool,
    /// Makes the span a link: `navigate` or `open_url` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Action>,
}

/// Image aspect ratio box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Aspect {
    /// 1 : 1, cropped to fill.
    #[default]
    Square,
    /// 16 : 9, cropped to fill.
    Wide,
    /// The picture's own ratio, full width.
    Original,
}

/// `image`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Image {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub url: String,
    #[serde(default)]
    pub aspect: Aspect,
    /// Accessible description; empty for decorative pictures (§11).
    pub alt: String,
    /// Colour shown while loading or if loading fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<Colour>,
}

/// `badge`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Badge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
    #[serde(default)]
    pub tone: Tone,
}

/// Avatar size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AvatarSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// `avatar`: `url` when present, else initials from `name`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Avatar {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display name: accessible label and source of the initials.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub size: AvatarSize,
}

/// `key_value`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyValue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub items: Vec<KeyValueItem>,
}

/// One label + value pair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyValueItem {
    pub label: String,
    pub value: DisplayValue,
}

/// `coin_amount`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoinAmount {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Whole coins (integers only, ADR-0004).
    pub amount: i64,
    #[serde(default)]
    pub style: TextStyle,
    #[serde(default)]
    pub tone: TextTone,
    /// Always show the sign (`+300`, `−300`), e.g. in ledger history.
    #[serde(default, skip_serializing_if = "is_false")]
    pub signed: bool,
}

/// `colour_swatch`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ColourSwatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub colour: Colour,
    /// Shown beside the swatch; clients show the hex code when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Default for Colour {
    fn default() -> Self {
        Self("#000000".into())
    }
}

/// `empty_state`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EmptyState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<Box<Button>>,
}

/// `banner`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Banner {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub tone: Tone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<Box<Button>>,
}

// --- Inputs -----------------------------------------------------------------------------------

/// Declarative text rules (§5), checked by clients for instant feedback and authoritatively by the
/// server ([`crate::validate::check_text`]). Lengths count Unicode code points.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TextRules {
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_len: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_len: Option<u32>,
    /// A simple regex anchored with `^…$`, in the subset shared by Rust `regex`, JavaScript and
    /// `NSRegularExpression`: literals, `.`, classes `[…]`, `\d \w \s`, groups, `|`, `? * + {m,n}`.
    /// No look-around or back-references. An empty value is only checked by `required`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// Message shown when `pattern` does not match (otherwise a generic one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_message: Option<String>,
}

/// On-screen keyboard and input semantics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Keyboard {
    #[default]
    Text,
    Email,
    Url,
    Number,
}

/// Automatic capitalisation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Autocapitalise {
    None,
    Words,
    #[default]
    Sentences,
    Characters,
}

/// `text_field`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TextField {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Help text under the field, e.g. "Up to 80 characters."
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default)]
    pub keyboard: Keyboard,
    #[serde(default)]
    pub autocapitalise: Autocapitalise,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(flatten)]
    pub rules: TextRules,
}

/// `text_area`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TextArea {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// Visible lines before scrolling (clients choose when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    #[serde(default)]
    pub keyboard: Keyboard,
    #[serde(default)]
    pub autocapitalise: Autocapitalise,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(flatten)]
    pub rules: TextRules,
}

/// How a `choice` is presented.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceStyle {
    Segmented,
    #[default]
    List,
    Menu,
    /// The options' pictures, three to a line; the labels are their accessible names. BUI 1.7: older
    /// clients get `menu`.
    Pictures,
}

/// One option of a `choice`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
    /// Secondary text, e.g. a price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The option's picture; every option of a `pictures` choice has one. BUI 1.7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Shown under the options while this one is chosen: what it would do, and the button that does it.
    /// No inputs. BUI 1.7: older clients get the options, then one plain button ([`crate::screen::adapt`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shows: Vec<Component>,
}

/// `choice`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub label: String,
    pub options: Vec<ChoiceOption>,
    #[serde(default)]
    pub style: ChoiceStyle,
    /// Selected option `value`; none selected when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

/// `toggle`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Toggle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub value: bool,
    /// What it is about, in small under the label. BUI 1.8: older clients leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    /// Run when somebody switches it: a `submit`, which sends the form with the new value. BUI 1.8: for older
    /// clients the form keeps a button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_change: Option<Action>,
}

/// `stepper`: an integer in `min..=max`, moved by `step`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stepper {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub label: String,
    pub min: i64,
    pub max: i64,
    #[serde(default = "one")]
    pub step: i64,
    pub value: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

fn one() -> i64 {
    1
}

/// `hidden`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hidden {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub value: FormValue,
}

// --- Interactive ------------------------------------------------------------------------------

/// Button style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    Primary,
    #[default]
    Secondary,
    Destructive,
    Plain,
}

/// A confirmation dialog shown before the action runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Confirm {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub confirm_label: String,
    pub cancel_label: String,
    /// Style the confirm button as destructive.
    #[serde(default, skip_serializing_if = "is_false")]
    pub destructive: bool,
}

/// `button`. While its `submit` / `call` action is in flight the client disables it and shows progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Button {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub label: String,
    #[serde(default)]
    pub style: ButtonStyle,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Confirm>,
    /// Shown before the label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a11y_label: Option<String>,
}

/// `icon_button`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IconButton {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub icon: Icon,
    /// Accessible name and tooltip; shown as text if the icon is unknown.
    pub label: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Confirm>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

/// `link`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Link {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub label: String,
    /// `navigate` or `open_url`.
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a11y_label: Option<String>,
}

/// `form`: groups inputs. Values are sent as a flat JSON object keyed by input `name` (§5).
///
/// A `submit` action inside the form (or naming it via `form`) posts its values. `submit`, when set,
/// is run on implicit submission (Return in a single-line field).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Form {
    /// Required: footer buttons address the form by id.
    pub id: String,
    #[serde(default)]
    pub children: Vec<Component>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit: Option<Action>,
}

// --- BUI 1.7 ----------------------------------------------------------------------------------

/// One picture of `pictures`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Picture {
    /// Square.
    pub image: String,
    pub title: String,
    pub action: Action,
}

/// `pictures`: one or more pictures with their names, three to a line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Pictures {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub items: Vec<Picture>,
}

// --- BUI 1.9 ----------------------------------------------------------------------------------

/// `meter`: `value` out of `max` as a row of columns that rise together, highest in the middle. For
/// something that moves, such as a sound; `progress` is for how far along something is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Meter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// What is measured, in words: the accessible name. Not shown.
    pub label: String,
    /// More than `max` is drawn as full.
    #[serde(default)]
    pub value: u64,
    #[serde(default = "Meter::default_max")]
    #[schemars(range(min = 1))]
    pub max: u64,
    /// Colour of the columns; the theme's accent when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

impl Meter {
    fn default_max() -> u64 {
        100
    }
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            id: None,
            label: String::new(),
            value: 0,
            max: Self::default_max(),
            tone: None,
        }
    }
}

/// One line of a `transcript`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptLine {
    pub text: String,
    /// When it was said (RFC 3339). Shown as the time of day where the reader is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// `transcript`: what was said, oldest first. Every line runs in the direction of its own script.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Transcript {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The accessible name: "What was said".
    pub label: String,
    #[serde(default)]
    pub lines: Vec<TranscriptLine>,
    /// Words after the last line that may still change, drawn quieter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// Shown instead while there is nothing at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_apply_when_props_are_missing() {
        let c: Component = serde_json::from_value(json!({ "type": "text", "text": "x" })).unwrap();
        assert_eq!(
            c,
            Component::Text(Text {
                text: "x".into(),
                ..Text::default()
            })
        );
        let c: Component = serde_json::from_value(
            json!({ "type": "stepper", "name": "d", "label": "Days", "min": 1, "max": 9, "value": 3 }),
        )
        .unwrap();
        let Component::Stepper(s) = c else {
            panic!("not a stepper")
        };
        assert_eq!(s.step, 1);
    }

    #[test]
    fn progress_defaults_to_an_empty_accent_bar_out_of_a_hundred() {
        let c: Component = serde_json::from_value(json!({ "type": "progress" })).unwrap();
        assert_eq!(c, Component::Progress(Progress::default()));
        assert_eq!(
            serde_json::to_value(c).unwrap(),
            json!({ "type": "progress", "value": 0, "max": 100, "style": "bar" })
        );
        let ring = json!({
            "type": "progress", "value": 1499, "max": 1500, "style": "ring", "label": "24:59",
            "caption": "Focus", "tone": "danger"
        });
        let c: Component = serde_json::from_value(ring.clone()).unwrap();
        assert_eq!(serde_json::to_value(c).unwrap(), ring);
        for bad in [json!(-1), json!(1.5), json!("1")] {
            let doc = json!({ "type": "progress", "value": bad });
            assert!(serde_json::from_value::<Component>(doc).is_err());
        }
    }

    #[test]
    fn text_rules_are_flattened_into_inputs() {
        let f = TextField {
            name: "title".into(),
            label: "Title".into(),
            rules: TextRules {
                required: true,
                max_len: Some(80),
                ..TextRules::default()
            },
            ..TextField::default()
        };
        assert_eq!(
            serde_json::to_value(Component::TextField(f)).unwrap(),
            json!({
                "type": "text_field", "name": "title", "label": "Title", "keyboard": "text",
                "autocapitalise": "sentences", "required": true, "max_len": 80
            })
        );
    }

    #[test]
    fn list_rows_carry_no_type() {
        let l = List {
            rows: vec![Row {
                title: "A".into(),
                ..Row::default()
            }],
            ..List::default()
        };
        assert_eq!(
            serde_json::to_value(Component::List(l)).unwrap(),
            json!({ "type": "list", "rows": [{ "title": "A" }] })
        );
    }
}

// --- BUI 1.1 ----------------------------------------------------------------------------------

/// `menu`: a button (`icon`, `label` as its accessible name) that opens a list of actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Menu {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Accessible name of the button; shown as text if the icon is unknown.
    pub label: String,
    #[serde(default = "Menu::default_icon")]
    pub icon: Icon,
    pub items: Vec<MenuItem>,
}

impl Menu {
    fn default_icon() -> Icon {
        Icon::More
    }
}

/// One entry of a `menu`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MenuItem {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Confirm>,
    /// Shown in the danger colour (delete, leave).
    #[serde(default, skip_serializing_if = "is_false")]
    pub destructive: bool,
    /// Shown with a tick: the current choice in a menu of options (a colour, a sort order).
    #[serde(default, skip_serializing_if = "is_false")]
    pub checked: bool,
}

// --- BUI 1.2 ----------------------------------------------------------------------------------

/// `embed`: the `body` of the screen at `route`, fetched from the same API as the enclosing screen
/// (`GET /v1/ui/screens{route}`) and drawn in place. The embedded screen's title, toolbar, footer and
/// presentation are ignored; an `embed` inside embedded content renders its fallback (one level only).
/// While loading the client shows a skeleton; on any failure, the `fallback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Embed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The route to fetch, in the enclosing screen's API (e.g. `/pages/blocks/listing-tips`).
    pub route: String,
    /// Shown by clients without BUI 1.2, and when the content cannot be loaded. Core components only.
    pub fallback: Box<Component>,
}

// --- BUI 1.4 ----------------------------------------------------------------------------------

/// How a `progress` is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProgressStyle {
    /// A horizontal bar, with the label (start) and the caption (end) above it.
    #[default]
    Bar,
    /// A circle that fills clockwise from the top, with the label large in its middle and the caption
    /// small under the label.
    Ring,
}

/// `progress`: `value` out of `max`, as a bar or a ring. It only shows a state; the texts are not
/// computed from the numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// More than `max` is drawn as full.
    #[serde(default)]
    pub value: u64,
    #[serde(default = "Progress::default_max")]
    #[schemars(range(min = 1))]
    pub max: u64,
    #[serde(default)]
    pub style: ProgressStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Colour of the filled part; the theme's accent when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

impl Progress {
    fn default_max() -> u64 {
        100
    }
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            id: None,
            value: 0,
            max: Self::default_max(),
            style: ProgressStyle::default(),
            label: None,
            caption: None,
            tone: None,
        }
    }
}

// --- BUI 1.6 ----------------------------------------------------------------------------------

/// What one square of `squares` stands for, and so how they are laid out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SquaresStyle {
    /// A day each, 15 to a line: `value` are left, `added` are about to be bought.
    #[default]
    Days,
    /// Days in one line of 30, for a card. Full when more than 30 are left.
    Line,
    /// One person or thing each, up to 20: `value` out of `total`.
    Each,
    /// Always 100, one per cent each: `value` out of `total`.
    Share,
}

/// `squares`: lit and unlit squares. `label` says it in words: the accessible name, and what clients
/// without BUI 1.6 show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Squares {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub label: String,
    #[serde(default)]
    pub style: SquaresStyle,
    /// Lit squares.
    pub value: u32,
    /// How many there are at least; more lit ones make more.
    pub total: u32,
    /// Brighter ones after the lit ones (`days`): what a choice would add.
    #[serde(default, skip_serializing_if = "nothing_added")]
    pub added: u32,
}

fn nothing_added(n: &u32) -> bool {
    *n == 0
}

/// One number of `stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stat {
    /// As shown: "48", "62%".
    pub value: String,
    /// What is counted: "people opened it".
    pub label: String,
    /// How it moved, in words: "6 more than last week".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
}

/// `stats`: one to three numbers side by side.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub items: Vec<Stat>,
}

/// One day of a `day_chart`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChartDay {
    /// Shown and read out with the number: "Sat 27 March".
    pub label: String,
    pub value: u64,
}

/// `day_chart`: a column of squares per day. Pointing at a day or pressing it shows its number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DayChart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// What is counted: "Tiles going up each day".
    pub label: String,
    /// Oldest first.
    pub days: Vec<ChartDay>,
    /// Under the first and the last day: "16 March", "Today".
    pub first: String,
    pub last: String,
}
