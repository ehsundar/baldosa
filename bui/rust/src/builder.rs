//! Ergonomic builders, so screens read like their layout:
//!
//! ```
//! use bui::{build::*, ui, Action, Key, TextStyle};
//!
//! let screen = Screen::sheet("wallet", "/wallet")
//!     .title("Wallet")
//!     .refresh_on([Key::wallet()])
//!     .body(ui![
//!         section("Balance", ui![coin_amount(300).style(TextStyle::Title)]),
//!         form("redeem", ui![text_field("code", "Voucher code").required().max_len(32)]),
//!     ])
//!     .footer(ui![button("Redeem", Action::submit_form("voucher.redeem", "redeem")).primary()]);
//! assert_eq!(screen.footer.len(), 1);
//! ```
//!
//! Every constructor returns the plain protocol struct (or a thin wrapper for stacks); chained setters
//! fill optional props; `ui![…]` converts each item into a [`Component`].

use std::collections::BTreeMap;

pub use crate::{
    actions::{Action, GridZoom, Params},
    components::*,
    islands::*,
    screen::{Detent, Presentation, Refresh, Screen},
    values::*,
};

/// Builds a `Vec<Component>` from heterogeneous builder values: `ui![text("a"), button(…)]`.
#[macro_export]
macro_rules! ui {
    () => { ::std::vec::Vec::<$crate::Component>::new() };
    ($($c:expr),+ $(,)?) => { ::std::vec![$($crate::Component::from($c)),+] };
}

// --- Screen -----------------------------------------------------------------------------------

impl Screen {
    /// An empty screen for `route`, built for [`crate::BUI_VERSION`].
    pub fn new(
        id: impl Into<String>,
        route: impl Into<String>,
        presentation: Presentation,
    ) -> Self {
        Self {
            bui: crate::BUI_VERSION.to_owned(),
            id: id.into(),
            route: route.into(),
            title: None,
            presentation,
            detents: Vec::new(),
            refresh: None,
            toolbar: Vec::new(),
            body: Vec::new(),
            footer: Vec::new(),
            document: None,
        }
    }

    pub fn push(id: impl Into<String>, route: impl Into<String>) -> Self {
        Self::new(id, route, Presentation::Push)
    }

    /// A sheet with both detents (`medium`, `large`).
    pub fn sheet(id: impl Into<String>, route: impl Into<String>) -> Self {
        Self::new(id, route, Presentation::Sheet).detents([Detent::Medium, Detent::Large])
    }

    pub fn full_screen(id: impl Into<String>, route: impl Into<String>) -> Self {
        Self::new(id, route, Presentation::FullScreen)
    }

    pub fn root(id: impl Into<String>, route: impl Into<String>) -> Self {
        Self::new(id, route, Presentation::Root)
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn presentation(mut self, p: Presentation) -> Self {
        self.presentation = p;
        self
    }

    pub fn detents(mut self, detents: impl IntoIterator<Item = Detent>) -> Self {
        self.detents = detents.into_iter().collect();
        self
    }

    /// Adds invalidation keys this screen depends on.
    pub fn refresh_on(mut self, keys: impl IntoIterator<Item = Key>) -> Self {
        self.refresh
            .get_or_insert_with(Refresh::default)
            .keys
            .extend(keys);
        self
    }

    /// Refetch every time the screen appears.
    pub fn refresh_on_appear(mut self) -> Self {
        self.refresh.get_or_insert_with(Refresh::default).on_appear = true;
        self
    }

    /// Makes the screen a document printed on `paper` (BUI 1.3).
    pub fn document(mut self, document: crate::Document) -> Self {
        self.document = Some(document);
        self
    }

    pub fn toolbar(mut self, items: Vec<Component>) -> Self {
        self.toolbar.extend(items);
        self
    }

    pub fn body(mut self, items: Vec<Component>) -> Self {
        self.body.extend(items);
        self
    }

    pub fn footer(mut self, items: Vec<Component>) -> Self {
        self.footer.extend(items);
        self
    }

    /// The screen every request gets when the client is below the minimum version (§9 rule 4).
    /// Strings are passed in so they can be localised.
    pub fn update_required(
        title: &str,
        message: &str,
        button_label: &str,
        store_url: &str,
    ) -> Self {
        Self::root("update_required", "/update-required")
            .title(title)
            .body(ui![empty_state(title)
                .icon(Icon::Refresh)
                .message(message)
                .button(
                    button(button_label, Action::open_url_trusted(store_url)).primary()
                )])
    }
}

// --- Actions ----------------------------------------------------------------------------------

impl Action {
    pub fn navigate(route: impl Into<String>) -> Self {
        Self::Navigate {
            route: route.into(),
            presentation: None,
        }
    }

    pub fn navigate_as(route: impl Into<String>, presentation: Presentation) -> Self {
        Self::Navigate {
            route: route.into(),
            presentation: Some(presentation),
        }
    }

    pub fn dismiss() -> Self {
        Self::Dismiss {}
    }

    /// Submit the enclosing form to `action_id`.
    pub fn submit(action_id: impl Into<String>) -> Self {
        Self::Submit {
            action_id: action_id.into(),
            extra: Params::new(),
            form: None,
        }
    }

    /// Submit the form with id `form` (e.g. from a footer button).
    pub fn submit_form(action_id: impl Into<String>, form: impl Into<String>) -> Self {
        Self::Submit {
            action_id: action_id.into(),
            extra: Params::new(),
            form: Some(form.into()),
        }
    }

    pub fn call(action_id: impl Into<String>) -> Self {
        Self::Call {
            action_id: action_id.into(),
            params: Params::new(),
        }
    }

    /// Adds a `call` param or a `submit` extra value (no-op for other actions).
    pub fn param(mut self, name: impl Into<String>, value: impl Into<FormValue>) -> Self {
        if let Self::Call { params: map, .. } | Self::Submit { extra: map, .. } = &mut self {
            map.insert(name.into(), value.into());
        }
        self
    }

    /// Opens an external URL; the client shows the destination first.
    pub fn open_url(url: impl Into<String>) -> Self {
        Self::OpenUrl {
            url: url.into(),
            trusted: false,
        }
    }

    /// Opens a link someone published here, and tells their site where the visitor comes from
    /// (`utm_source=baldosa`, unless the link says it itself).
    pub fn open_published_url(url: &str) -> Self {
        let (rest, fragment) = url
            .split_once('#')
            .map_or((url, None), |(rest, f)| (rest, Some(f)));
        let query = rest.split_once('?').map(|(_, q)| q);
        if query.is_some_and(|q| q.split('&').any(|p| p.starts_with("utm_source="))) {
            return Self::open_url(url);
        }
        let join = match query {
            None => "?",
            Some("") => "",
            Some(q) if q.ends_with('&') => "",
            Some(_) => "&",
        };
        let fragment = fragment.map(|f| format!("#{f}")).unwrap_or_default();
        Self::open_url(format!("{rest}{join}utm_source=baldosa{fragment}"))
    }

    /// Opens one of our own URLs without the destination prompt.
    pub fn open_url_trusted(url: impl Into<String>) -> Self {
        Self::OpenUrl {
            url: url.into(),
            trusted: true,
        }
    }

    pub fn share(url: impl Into<String>, text: Option<String>) -> Self {
        Self::Share {
            url: url.into(),
            text,
        }
    }

    pub fn copy(text: impl Into<String>, toast: impl Into<String>) -> Self {
        Self::Copy {
            text: text.into(),
            toast: toast.into(),
        }
    }

    pub fn refresh(keys: impl IntoIterator<Item = Key>) -> Self {
        Self::Refresh {
            keys: keys.into_iter().collect(),
        }
    }

    pub fn grid_focus(x: i32, y: i32, zoom: Option<GridZoom>) -> Self {
        Self::GridFocus { x, y, zoom }
    }

    pub fn sign_in(then: Option<Action>) -> Self {
        Self::SignIn {
            then: then.map(Box::new),
        }
    }

    pub fn sign_out() -> Self {
        Self::SignOut {}
    }

    /// `print` (BUI 1.3), without a fallback.
    pub fn print() -> Self {
        Self::Print { fallback: None }
    }
}

// --- Conversions and id setters ---------------------------------------------------------------

macro_rules! component_from {
    ($($ty:ident => $variant:ident),* $(,)?) => {$(
        impl From<$ty> for Component {
            fn from(c: $ty) -> Self {
                Component::$variant(c)
            }
        }
    )*};
}

component_from!(
    Section => Section, List => List, Row => Row, Spacer => Spacer, Divider => Divider, Card => Card,
    Text => Text, RichText => RichText, Image => Image, Badge => Badge, Avatar => Avatar,
    KeyValue => KeyValue, CoinAmount => CoinAmount, ColourSwatch => ColourSwatch,
    EmptyState => EmptyState, Banner => Banner, TextField => TextField, TextArea => TextArea,
    Choice => Choice, Toggle => Toggle, Stepper => Stepper, Hidden => Hidden, Button => Button,
    IconButton => IconButton, Link => Link, Form => Form, Native => Native, Menu => Menu,
    Embed => Embed, Progress => Progress, Squares => Squares, Stats => Stats,
    DayChart => DayChart, Pictures => Pictures, Meter => Meter, Transcript => Transcript,
);

macro_rules! with_id {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// Sets the component `id`.
            pub fn id(mut self, id: impl Into<String>) -> Self {
                self.id = Some(id.into());
                self
            }
        }
    )*};
}

with_id!(
    Stack,
    Section,
    List,
    Row,
    Spacer,
    Divider,
    Card,
    Text,
    RichText,
    Image,
    Badge,
    Avatar,
    KeyValue,
    CoinAmount,
    ColourSwatch,
    EmptyState,
    Banner,
    TextField,
    TextArea,
    Choice,
    Toggle,
    Stepper,
    Hidden,
    Button,
    IconButton,
    Link,
    Native,
    Menu,
    Embed,
    Progress,
    Squares,
    Stats,
    DayChart,
    Pictures,
    Meter,
    Transcript,
);

// --- Layout -----------------------------------------------------------------------------------

/// A `vstack` or `hstack` under construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackBuilder {
    horizontal: bool,
    stack: Stack,
}

impl StackBuilder {
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.stack.id = Some(id.into());
        self
    }

    pub fn spacing(mut self, spacing: Spacing) -> Self {
        self.stack.spacing = spacing;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.stack.align = align;
        self
    }

    /// Children flow onto new lines (`hstack`, BUI 1.3).
    pub fn wrap(mut self) -> Self {
        self.stack.wrap = true;
        self
    }
}

impl From<StackBuilder> for Component {
    fn from(b: StackBuilder) -> Self {
        if b.horizontal {
            Component::HStack(b.stack)
        } else {
            Component::VStack(b.stack)
        }
    }
}

pub fn vstack(children: Vec<Component>) -> StackBuilder {
    StackBuilder {
        horizontal: false,
        stack: Stack {
            children,
            ..Stack::default()
        },
    }
}

pub fn hstack(children: Vec<Component>) -> StackBuilder {
    StackBuilder {
        horizontal: true,
        stack: Stack {
            children,
            ..Stack::default()
        },
    }
}

/// A titled section.
pub fn section(title: impl Into<String>, children: Vec<Component>) -> Section {
    Section {
        title: Some(title.into()),
        children,
        ..Section::default()
    }
}

/// A section without a title.
pub fn group(children: Vec<Component>) -> Section {
    Section {
        children,
        ..Section::default()
    }
}

impl Section {
    /// Only the title shows until somebody opens it (BUI 1.8).
    pub fn folded(mut self) -> Self {
        self.folded = true;
        self
    }

    pub fn footer(mut self, text: impl Into<String>) -> Self {
        self.footer = Some(text.into());
        self
    }
}

pub fn list(rows: Vec<Row>) -> List {
    List {
        rows,
        ..List::default()
    }
}

impl List {
    /// Route of the next page; skeleton rows to show while it loads.
    pub fn next(mut self, route: impl Into<String>, placeholder_rows: u32) -> Self {
        self.next = Some(route.into());
        self.placeholder_rows = Some(placeholder_rows);
        self
    }

    /// Shown when there are no rows.
    pub fn empty(mut self, c: impl Into<Component>) -> Self {
        self.empty = Some(Box::new(c.into()));
        self
    }
}

pub fn row(title: impl Into<String>) -> Row {
    Row {
        title: title.into(),
        ..Row::default()
    }
}

impl Row {
    pub fn subtitle(mut self, s: impl Into<String>) -> Self {
        self.subtitle = Some(s.into());
        self
    }

    pub fn leading(mut self, l: RowLeading) -> Self {
        self.leading = Some(l);
        self
    }

    pub fn icon(self, icon: Icon) -> Self {
        self.leading(RowLeading::Icon { icon })
    }

    pub fn trailing(mut self, t: RowTrailing) -> Self {
        self.trailing = Some(t);
        self
    }

    pub fn trailing_text(self, text: impl Into<String>) -> Self {
        self.trailing(RowTrailing::Text {
            text: text.into(),
            tone: TextTone::Secondary,
        })
    }

    pub fn trailing_value(self, value: DisplayValue) -> Self {
        self.trailing(RowTrailing::Value { value })
    }

    pub fn action(mut self, a: Action) -> Self {
        self.action = Some(a);
        self
    }

    pub fn a11y_label(mut self, s: impl Into<String>) -> Self {
        self.a11y_label = Some(s.into());
        self
    }

    /// A checkbox before the title that runs `action` when toggled (BUI 1.1).
    pub fn check(self, checked: bool, action: Action) -> Self {
        self.leading(RowLeading::Check {
            checked,
            action,
            tone: Tone::Neutral,
        })
    }

    /// The tone of the row's checkbox (set after [`Row::check`]).
    pub fn check_tone(mut self, t: Tone) -> Self {
        if let Some(RowLeading::Check { tone, .. }) = &mut self.leading {
            *tone = t;
        }
        self
    }

    /// A badge under the title (BUI 1.1).
    pub fn badge(mut self, b: Badge) -> Self {
        self.badges.push(b);
        self
    }

    /// Nesting level, capped at [`MAX_ROW_INDENT`] (BUI 1.1).
    pub fn indent(mut self, level: u8) -> Self {
        self.indent = level.min(MAX_ROW_INDENT);
        self
    }
}

/// A `⋯` menu (BUI 1.1); `label` is the button's accessible name.
pub fn menu(label: impl Into<String>, items: Vec<MenuItem>) -> Menu {
    Menu {
        id: None,
        label: label.into(),
        icon: Icon::More,
        items,
    }
}

impl Menu {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
    }
}

pub fn menu_item(label: impl Into<String>, action: Action) -> MenuItem {
    MenuItem {
        label: label.into(),
        icon: None,
        action,
        confirm: None,
        destructive: false,
        checked: false,
    }
}

impl MenuItem {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn confirm(mut self, c: Confirm) -> Self {
        self.confirm = Some(c);
        self
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

pub fn spacer() -> Spacer {
    Spacer::default()
}

pub fn divider() -> Divider {
    Divider::default()
}

pub fn card(children: Vec<Component>) -> Card {
    Card {
        children,
        ..Card::default()
    }
}

impl Card {
    /// An edge in this colour: the card needs somebody (BUI 1.7).
    pub fn tone(mut self, t: Tone) -> Self {
        self.tone = Some(t);
        self
    }

    pub fn action(mut self, a: Action) -> Self {
        self.action = Some(a);
        self
    }
}

// --- Content ----------------------------------------------------------------------------------

pub fn text(t: impl Into<String>) -> Text {
    Text {
        text: t.into(),
        ..Text::default()
    }
}

/// `text` in the `title` style.
pub fn title(t: impl Into<String>) -> Text {
    text(t).style(TextStyle::Title)
}

/// `text` in the `headline` style.
pub fn headline(t: impl Into<String>) -> Text {
    text(t).style(TextStyle::Headline)
}

/// `text` in the `caption` style, secondary tone.
pub fn caption(t: impl Into<String>) -> Text {
    text(t).style(TextStyle::Caption).tone(TextTone::Secondary)
}

impl Text {
    pub fn style(mut self, s: TextStyle) -> Self {
        self.style = s;
        self
    }

    pub fn tone(mut self, t: TextTone) -> Self {
        self.tone = t;
        self
    }
}

pub fn rich_text(spans: Vec<Span>) -> RichText {
    RichText {
        spans,
        ..RichText::default()
    }
}

impl RichText {
    pub fn style(mut self, s: TextStyle) -> Self {
        self.style = s;
        self
    }

    pub fn tone(mut self, t: TextTone) -> Self {
        self.tone = t;
        self
    }
}

pub fn span(t: impl Into<String>) -> Span {
    Span {
        text: t.into(),
        ..Span::default()
    }
}

impl Span {
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    /// Crossed out (BUI 1.5; plain text to older clients).
    pub fn strike(mut self) -> Self {
        self.strike = true;
        self
    }

    /// Fixed-width code (BUI 1.5; plain text to older clients).
    pub fn code(mut self) -> Self {
        self.code = true;
        self
    }

    /// `navigate` or `open_url`.
    pub fn link(mut self, a: Action) -> Self {
        self.link = Some(a);
        self
    }
}

pub fn image(url: impl Into<String>, alt: impl Into<String>) -> Image {
    Image {
        url: url.into(),
        alt: alt.into(),
        ..Image::default()
    }
}

impl Image {
    pub fn aspect(mut self, a: Aspect) -> Self {
        self.aspect = a;
        self
    }

    pub fn placeholder(mut self, c: Colour) -> Self {
        self.placeholder = Some(c);
        self
    }
}

pub fn badge(t: impl Into<String>, tone: Tone) -> Badge {
    Badge {
        id: None,
        text: t.into(),
        tone,
    }
}

pub fn avatar(name: impl Into<String>) -> Avatar {
    Avatar {
        name: name.into(),
        ..Avatar::default()
    }
}

impl Avatar {
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    pub fn size(mut self, s: AvatarSize) -> Self {
        self.size = s;
        self
    }
}

pub fn key_value(items: impl IntoIterator<Item = (String, DisplayValue)>) -> KeyValue {
    KeyValue {
        id: None,
        items: items
            .into_iter()
            .map(|(label, value)| KeyValueItem { label, value })
            .collect(),
    }
}

impl DisplayValue {
    pub fn text(v: impl Into<String>) -> Self {
        Self::Text { value: v.into() }
    }

    pub fn coins(v: i64) -> Self {
        Self::Coins { value: v }
    }

    pub fn number(v: i64) -> Self {
        Self::Number { value: v }
    }

    /// `value` is RFC 3339 in UTC.
    pub fn datetime(value: impl Into<String>, style: crate::values::DateStyle) -> Self {
        Self::Datetime {
            value: value.into(),
            style,
        }
    }
}

pub fn coin_amount(amount: i64) -> CoinAmount {
    CoinAmount {
        amount,
        ..CoinAmount::default()
    }
}

impl CoinAmount {
    pub fn style(mut self, s: TextStyle) -> Self {
        self.style = s;
        self
    }

    pub fn tone(mut self, t: TextTone) -> Self {
        self.tone = t;
        self
    }

    pub fn signed(mut self) -> Self {
        self.signed = true;
        self
    }
}

pub fn colour_swatch(colour: Colour) -> ColourSwatch {
    ColourSwatch {
        id: None,
        colour,
        label: None,
    }
}

impl ColourSwatch {
    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }
}

pub fn empty_state(title: impl Into<String>) -> EmptyState {
    EmptyState {
        title: title.into(),
        ..EmptyState::default()
    }
}

impl EmptyState {
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }

    pub fn message(mut self, m: impl Into<String>) -> Self {
        self.message = Some(m.into());
        self
    }

    pub fn button(mut self, b: Button) -> Self {
        self.button = Some(Box::new(b));
        self
    }
}

pub fn banner(tone: Tone, t: impl Into<String>) -> Banner {
    Banner {
        id: None,
        tone,
        title: None,
        text: t.into(),
        button: None,
    }
}

impl Banner {
    pub fn title(mut self, t: impl Into<String>) -> Self {
        self.title = Some(t.into());
        self
    }

    pub fn button(mut self, b: Button) -> Self {
        self.button = Some(Box::new(b));
        self
    }
}

// --- Inputs -----------------------------------------------------------------------------------

macro_rules! text_input_setters {
    ($($ty:ident),*) => {$(
        impl $ty {
            pub fn placeholder(mut self, p: impl Into<String>) -> Self {
                self.placeholder = Some(p.into());
                self
            }

            pub fn value(mut self, v: impl Into<String>) -> Self {
                self.value = Some(v.into());
                self
            }

            pub fn help(mut self, h: impl Into<String>) -> Self {
                self.help = Some(h.into());
                self
            }

            pub fn keyboard(mut self, k: Keyboard) -> Self {
                self.keyboard = k;
                self
            }

            pub fn autocapitalise(mut self, a: Autocapitalise) -> Self {
                self.autocapitalise = a;
                self
            }

            pub fn disabled(mut self) -> Self {
                self.disabled = true;
                self
            }

            pub fn required(mut self) -> Self {
                self.rules.required = true;
                self
            }

            /// Minimum length in code points.
            pub fn min_len(mut self, n: u32) -> Self {
                self.rules.min_len = Some(n);
                self
            }

            /// Maximum length in code points; pass the cap from `[limits]`.
            pub fn max_len(mut self, n: u32) -> Self {
                self.rules.max_len = Some(n);
                self
            }

            /// An anchored simple regex (see [`TextRules::pattern`]) and the message shown on mismatch.
            pub fn pattern(mut self, p: impl Into<String>, message: impl Into<String>) -> Self {
                self.rules.pattern = Some(p.into());
                self.rules.pattern_message = Some(message.into());
                self
            }
        }
    )*};
}

text_input_setters!(TextField, TextArea);

pub fn text_field(name: impl Into<String>, label: impl Into<String>) -> TextField {
    TextField {
        name: name.into(),
        label: label.into(),
        ..TextField::default()
    }
}

pub fn text_area(name: impl Into<String>, label: impl Into<String>) -> TextArea {
    TextArea {
        name: name.into(),
        label: label.into(),
        ..TextArea::default()
    }
}

impl TextArea {
    pub fn lines(mut self, n: u32) -> Self {
        self.lines = Some(n);
        self
    }
}

pub fn choice(
    name: impl Into<String>,
    label: impl Into<String>,
    options: Vec<ChoiceOption>,
) -> Choice {
    Choice {
        name: name.into(),
        label: label.into(),
        options,
        ..Choice::default()
    }
}

pub fn option(value: impl Into<String>, label: impl Into<String>) -> ChoiceOption {
    ChoiceOption {
        value: value.into(),
        label: label.into(),
        ..ChoiceOption::default()
    }
}

impl ChoiceOption {
    /// The option's picture, for [`ChoiceStyle::Pictures`] (BUI 1.7).
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image = Some(url.into());
        self
    }

    /// What stands under the options while this one is chosen (BUI 1.7).
    pub fn shows(mut self, children: Vec<Component>) -> Self {
        self.shows = children;
        self
    }

    pub fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }
}

impl Choice {
    pub fn style(mut self, s: ChoiceStyle) -> Self {
        self.style = s;
        self
    }

    pub fn value(mut self, v: impl Into<String>) -> Self {
        self.value = Some(v.into());
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

pub fn toggle(name: impl Into<String>, label: impl Into<String>, value: bool) -> Toggle {
    Toggle {
        name: name.into(),
        label: label.into(),
        value,
        ..Toggle::default()
    }
}

impl Toggle {
    /// What it is about, in small under the label (BUI 1.8).
    pub fn help(mut self, text: impl Into<String>) -> Self {
        self.help = Some(text.into());
        self
    }

    /// Submits as soon as it is switched (BUI 1.8).
    pub fn on_change(mut self, submit: Action) -> Self {
        self.on_change = Some(submit);
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

pub fn stepper(
    name: impl Into<String>,
    label: impl Into<String>,
    min: i64,
    max: i64,
    value: i64,
) -> Stepper {
    Stepper {
        id: None,
        name: name.into(),
        label: label.into(),
        min,
        max,
        step: 1,
        value,
        disabled: false,
    }
}

impl Stepper {
    pub fn step(mut self, s: i64) -> Self {
        self.step = s;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

pub fn hidden(name: impl Into<String>, value: impl Into<FormValue>) -> Hidden {
    Hidden {
        id: None,
        name: name.into(),
        value: value.into(),
    }
}

// --- Interactive ------------------------------------------------------------------------------

pub fn button(label: impl Into<String>, action: Action) -> Button {
    Button {
        id: None,
        label: label.into(),
        style: ButtonStyle::default(),
        action,
        confirm: None,
        icon: None,
        disabled: false,
        a11y_label: None,
    }
}

/// A confirmation dialog.
pub fn confirm(
    title: impl Into<String>,
    confirm_label: impl Into<String>,
    cancel_label: impl Into<String>,
) -> Confirm {
    Confirm {
        title: title.into(),
        message: None,
        confirm_label: confirm_label.into(),
        cancel_label: cancel_label.into(),
        destructive: false,
    }
}

impl Confirm {
    pub fn message(mut self, m: impl Into<String>) -> Self {
        self.message = Some(m.into());
        self
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

impl Button {
    pub fn style(mut self, s: ButtonStyle) -> Self {
        self.style = s;
        self
    }

    pub fn primary(self) -> Self {
        self.style(ButtonStyle::Primary)
    }

    pub fn destructive(self) -> Self {
        self.style(ButtonStyle::Destructive)
    }

    pub fn plain(self) -> Self {
        self.style(ButtonStyle::Plain)
    }

    pub fn confirm(mut self, c: Confirm) -> Self {
        self.confirm = Some(c);
        self
    }

    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }

    pub fn a11y_label(mut self, l: impl Into<String>) -> Self {
        self.a11y_label = Some(l.into());
        self
    }
}

pub fn icon_button(icon: Icon, label: impl Into<String>, action: Action) -> IconButton {
    IconButton {
        id: None,
        icon,
        label: label.into(),
        action,
        confirm: None,
        disabled: false,
    }
}

impl IconButton {
    pub fn confirm(mut self, c: Confirm) -> Self {
        self.confirm = Some(c);
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

pub fn link(label: impl Into<String>, action: Action) -> Link {
    Link {
        id: None,
        label: label.into(),
        action,
        a11y_label: None,
    }
}

pub fn form(id: impl Into<String>, children: Vec<Component>) -> Form {
    Form {
        id: id.into(),
        children,
        submit: None,
    }
}

impl Form {
    /// Action run on implicit submission (Return in a single-line field).
    pub fn on_submit(mut self, a: Action) -> Self {
        self.submit = Some(a);
        self
    }
}

// --- Islands ----------------------------------------------------------------------------------

/// A native island with its fallback.
pub fn native(island: Island, fallback: impl Into<Component>) -> Native {
    Native {
        id: None,
        island,
        fallback: Box::new(fallback.into()),
    }
}

/// The `editor` island for the form field `name`, with a plain `text_area` for clients without it.
/// Shape it with [`Editor`]'s methods, or give it another fallback with [`Editor::fallback`].
pub fn editor(name: impl Into<String>, label: impl Into<String>) -> Editor {
    Editor {
        props: EditorProps {
            name: name.into(),
            label: label.into(),
            ..EditorProps::default()
        },
        fallback: None,
    }
}

/// Builds the `editor` island ([`editor`]).
#[derive(Debug, Clone)]
pub struct Editor {
    props: EditorProps,
    fallback: Option<Component>,
}

impl Editor {
    /// The Markdown to start with.
    pub fn value(mut self, markdown: impl Into<String>) -> Self {
        self.props.value = markdown.into();
        self
    }

    pub fn placeholder(mut self, t: impl Into<String>) -> Self {
        self.props.placeholder = Some(t.into());
        self
    }

    pub fn help(mut self, t: impl Into<String>) -> Self {
        self.props.help = Some(t.into());
        self
    }

    pub fn required(mut self) -> Self {
        self.props.required = true;
        self
    }

    /// Most characters of the Markdown.
    pub fn max_len(mut self, n: u32) -> Self {
        self.props.max_len = Some(n);
        self
    }

    /// Height to start with, in lines of text.
    pub fn lines(mut self, n: u32) -> Self {
        self.props.lines = Some(n);
        self
    }

    /// The formatting offered, in the order of the toolbar ([`EditorTool::ALL`] by default).
    pub fn tools(mut self, tools: impl IntoIterator<Item = EditorTool>) -> Self {
        self.props.tools = tools.into_iter().collect();
        self
    }

    /// Adds a kind of block people can insert and edit in place.
    pub fn block(mut self, b: EditorBlock) -> Self {
        self.props.blocks.push(b);
        self
    }

    /// Lets people upload pictures.
    pub fn images(mut self, i: EditorImages) -> Self {
        self.props.images = Some(i);
        self
    }

    /// Fills the page: no frame, and a toolbar that stays in view.
    pub fn page(mut self) -> Self {
        self.props.look = EditorLook::Page;
        self
    }

    /// Saves the enclosing form with `action_id` while people write, `delay_ms` after they pause.
    pub fn autosave(mut self, action_id: impl Into<String>, delay_ms: u32) -> Self {
        self.props.autosave = Some(EditorAutosave {
            action_id: action_id.into(),
            delay_ms,
        });
        self
    }

    /// What clients without the island show instead of a `text_area`.
    pub fn fallback(mut self, c: impl Into<Component>) -> Self {
        self.fallback = Some(c.into());
        self
    }
}

impl From<Editor> for Component {
    fn from(e: Editor) -> Self {
        let p = e.props;
        let fallback = e.fallback.unwrap_or_else(|| {
            let mut area = text_area(p.name.clone(), p.label.clone())
                .value(p.value.clone())
                .lines(p.lines.unwrap_or(EDITOR_FALLBACK_LINES));
            if let Some(t) = &p.placeholder {
                area = area.placeholder(t.clone());
            }
            if let Some(t) = &p.help {
                area = area.help(t.clone());
            }
            if p.required {
                area = area.required();
            }
            if let Some(n) = p.max_len {
                area = area.max_len(n);
            }
            area.into()
        });
        native(Island::Editor(p), fallback).into()
    }
}

/// A kind of block for [`Editor::block`], stored as a fenced block named `kind`.
pub fn editor_block(kind: impl Into<String>, label: impl Into<String>) -> EditorBlock {
    EditorBlock {
        kind: kind.into(),
        label: label.into(),
        description: None,
        icon: None,
        fields: Vec::new(),
    }
}

impl EditorBlock {
    pub fn description(mut self, t: impl Into<String>) -> Self {
        self.description = Some(t.into());
        self
    }

    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }

    pub fn field(mut self, f: EditorField) -> Self {
        self.fields.push(f);
        self
    }
}

/// A field of an [`editor_block`].
pub fn editor_field(
    name: impl Into<String>,
    label: impl Into<String>,
    kind: EditorFieldKind,
) -> EditorField {
    EditorField {
        name: name.into(),
        label: label.into(),
        kind,
        required: false,
        max_len: None,
        max_items: None,
        placeholder: None,
        help: None,
    }
}

impl EditorField {
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Most characters; of one item, for a list.
    pub fn max_len(mut self, n: u32) -> Self {
        self.max_len = Some(n);
        self
    }

    pub fn max_items(mut self, n: u32) -> Self {
        self.max_items = Some(n);
        self
    }

    pub fn placeholder(mut self, t: impl Into<String>) -> Self {
        self.placeholder = Some(t.into());
        self
    }

    pub fn help(mut self, t: impl Into<String>) -> Self {
        self.help = Some(t.into());
        self
    }
}

/// An `embed` of the screen at `route` (BUI 1.2) with its core-only `fallback`.
pub fn embed(route: impl Into<String>, fallback: impl Into<Component>) -> Embed {
    Embed {
        id: None,
        route: route.into(),
        fallback: Box::new(fallback.into()),
    }
}

/// A `progress` bar at `value` out of `max` (BUI 1.4); [`Progress::ring`] makes it a ring.
pub fn progress(value: u64, max: u64) -> Progress {
    Progress {
        value,
        max,
        ..Progress::default()
    }
}

impl Progress {
    pub fn ring(mut self) -> Self {
        self.style = ProgressStyle::Ring;
        self
    }

    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }

    pub fn caption(mut self, c: impl Into<String>) -> Self {
        self.caption = Some(c.into());
        self
    }

    pub fn tone(mut self, t: Tone) -> Self {
        self.tone = Some(t);
        self
    }
}

/// `pictures` (BUI 1.7): pictures with their names, three to a line.
pub fn pictures(items: impl IntoIterator<Item = Picture>) -> Pictures {
    Pictures {
        items: items.into_iter().collect(),
        ..Pictures::default()
    }
}

pub fn picture(image: impl Into<String>, title: impl Into<String>, action: Action) -> Picture {
    Picture {
        image: image.into(),
        title: title.into(),
        action,
    }
}

/// `squares` (BUI 1.6): `value` of `total` days, 15 to a line; [`Squares::style`] for the other kinds.
pub fn squares(label: impl Into<String>, value: u32, total: u32) -> Squares {
    Squares {
        label: label.into(),
        value,
        total,
        ..Squares::default()
    }
}

impl Squares {
    pub fn style(mut self, s: SquaresStyle) -> Self {
        self.style = s;
        self
    }

    pub fn added(mut self, n: u32) -> Self {
        self.added = n;
        self
    }
}

/// One number of `stats`.
pub fn stat(value: impl ToString, label: impl Into<String>) -> Stat {
    Stat {
        value: value.to_string(),
        label: label.into(),
        change: None,
    }
}

impl Stat {
    pub fn change(mut self, c: impl Into<String>) -> Self {
        self.change = Some(c.into());
        self
    }
}

/// `stats` (BUI 1.6): one to three numbers side by side.
pub fn stats(items: impl IntoIterator<Item = Stat>) -> Stats {
    Stats {
        id: None,
        items: items.into_iter().collect(),
    }
}

/// `day_chart` (BUI 1.6): `days` as (label, value), oldest first; `first` and `last` stand under its ends.
pub fn day_chart(
    label: impl Into<String>,
    days: impl IntoIterator<Item = (String, u64)>,
    first: impl Into<String>,
    last: impl Into<String>,
) -> DayChart {
    DayChart {
        id: None,
        label: label.into(),
        days: days
            .into_iter()
            .map(|(label, value)| ChartDay { label, value })
            .collect(),
        first: first.into(),
        last: last.into(),
    }
}

/// `meter` (BUI 1.9): `value` out of 100; `label` says what is measured.
pub fn meter(label: impl Into<String>, value: u64) -> Meter {
    Meter {
        label: label.into(),
        value,
        ..Meter::default()
    }
}

/// `transcript` (BUI 1.9): lines as (RFC 3339 time, text), oldest first.
pub fn transcript(
    label: impl Into<String>,
    lines: impl IntoIterator<Item = (String, String)>,
) -> Transcript {
    Transcript {
        label: label.into(),
        lines: lines
            .into_iter()
            .map(|(at, text)| TranscriptLine { text, at: Some(at) })
            .collect(),
        ..Transcript::default()
    }
}

impl Transcript {
    /// Words after the last line that may still change.
    pub fn open(mut self, words: impl Into<String>) -> Self {
        self.open = Some(words.into());
        self
    }

    /// Shown while nothing was said.
    pub fn empty(mut self, text: impl Into<String>) -> Self {
        self.empty = Some(text.into());
        self
    }
}

/// Typed `published` map helper for tests and handlers.
pub fn published(entries: impl IntoIterator<Item = ((i32, i32), i64)>) -> BTreeMap<String, i64> {
    entries
        .into_iter()
        .map(|((cx, cy), v)| (format!("chunk:{cx},{cy}"), v))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builders_produce_the_documented_envelope() {
        let screen = Screen::sheet("tile", "/tile/3/-4")
            .title("Ehsan's bakery")
            .refresh_on_appear()
            .refresh_on([Key::tile(3, -4)])
            .toolbar(ui![icon_button(
                Icon::Share,
                "Share",
                Action::share("https://baldosa.app/tiles/@3,-4", None)
            )]);
        assert_eq!(
            serde_json::to_value(&screen).unwrap(),
            json!({
                "bui": "1.8", "id": "tile", "route": "/tile/3/-4", "title": "Ehsan's bakery",
                "presentation": "sheet", "detents": ["medium", "large"],
                "refresh": { "on_appear": true, "keys": ["tile:3:-4"] },
                "toolbar": [{ "type": "icon_button", "icon": "share", "label": "Share",
                    "action": { "type": "share", "url": "https://baldosa.app/tiles/@3,-4" } }]
            })
        );
    }

    #[test]
    fn ui_macro_accepts_mixed_builders() {
        let items = ui![
            text("a"),
            vstack(ui![divider()]).spacing(Spacing::S),
            button("b", Action::dismiss()).primary(),
        ];
        let names: Vec<_> = items.iter().map(Component::type_name).collect();
        assert_eq!(names, ["text", "vstack", "button"]);
        assert!(ui![].is_empty());
    }

    #[test]
    fn param_fills_call_params_and_submit_extra() {
        let a = Action::call("rental.create")
            .param("x", 3)
            .param("days", 30u32);
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            json!({ "type": "call", "action_id": "rental.create", "params": { "x": 3, "days": 30 } })
        );
        let s = Action::submit("listing.save").param("rental_id", "r1");
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            json!({ "type": "submit", "action_id": "listing.save", "extra": { "rental_id": "r1" } })
        );
        assert_eq!(Action::dismiss().param("x", 1), Action::dismiss());
    }

    #[test]
    fn update_required_screen_is_valid() {
        let s = Screen::update_required(
            "Update required",
            "This version of Baldosa is too old.",
            "Update",
            "https://apps.apple.com/app/id0",
        );
        s.validate(&crate::validate::Policy {
            max_document_bytes: 100_000,
            insecure_media_hosts: vec![],
        })
        .unwrap();
    }

    #[test]
    fn a_published_link_says_where_the_visitor_comes_from() {
        for (link, opened) in [
            ("https://a.org", "https://a.org?utm_source=baldosa"),
            (
                "https://a.org/x?y=1",
                "https://a.org/x?y=1&utm_source=baldosa",
            ),
            ("https://a.org/?", "https://a.org/?utm_source=baldosa"),
            (
                "https://a.org/#top",
                "https://a.org/?utm_source=baldosa#top",
            ),
            (
                "https://a.org/#a?b",
                "https://a.org/?utm_source=baldosa#a?b",
            ),
            (
                "https://a.org/?utm_source=me",
                "https://a.org/?utm_source=me",
            ),
        ] {
            assert_eq!(Action::open_published_url(link), Action::open_url(opened));
        }
    }
}
