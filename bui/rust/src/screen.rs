//! Screen envelope (`bui/docs/server-driven-ui.md` §4.1) and capability filtering (§9).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    capabilities::{BuiVersion, Capabilities},
    components::{
        Align, Button, ButtonStyle, Choice, ChoiceStyle, Component, List, Menu, Pictures, Progress,
        Row, RowLeading, Spacing, Stack, Text, TextTone, Tone, Transcript,
    },
    values::{Icon, Key},
};

/// A BUI screen document: layout and data for one route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Screen {
    /// Protocol version the document was built for, e.g. `"1.0"`.
    pub bui: String,
    /// Stable screen identifier (analytics, tests, client overrides).
    pub id: String,
    /// Canonical route; used for deep links, history and re-fetching.
    pub route: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub presentation: Presentation,
    /// For sheets: allowed heights. iOS detents; web uses a side panel ≥ 900 px, a bottom sheet below.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detents: Vec<Detent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<Refresh>,
    /// Toolbar items (usually `icon_button`s).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toolbar: Vec<Component>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body: Vec<Component>,
    /// Sticky components below the body, e.g. a primary button.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footer: Vec<Component>,
    /// The screen is a document that prints as such (BUI 1.3, `bui/docs/server-driven-ui.md` §4.1):
    /// printing shows only its body, on `paper`. Older clients never get it ([`Screen::for_client`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<Document>,
}

/// How a screen prints (BUI 1.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Document {
    pub paper: Paper,
    /// How the screen looks on screen: as usual, or as the printed sheet.
    #[serde(default)]
    pub look: DocumentLook,
    /// Offered as the name of the file when the document is saved as a PDF (the document title while
    /// printing). Plain text, at most [`MAX_FILE_NAME_CHARS`] characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

/// The longest `document.file_name`.
pub const MAX_FILE_NAME_CHARS: usize = 120;

/// Paper sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    /// ISO A4, 210 × 297 mm.
    A4,
}

/// How a document looks on screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocumentLook {
    /// Like any screen; only printing changes.
    #[default]
    Screen,
    /// As the printed sheet (white paper, the paper's width), so what you see is what prints.
    Paper,
}

/// How the client presents a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Presentation {
    Push,
    Sheet,
    FullScreen,
    /// Replace the current screen in place (same navigation depth).
    Replace,
    /// Clear the stack and show this screen at its root.
    Root,
}

/// Sheet heights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detent {
    Medium,
    Large,
}

/// When the client refetches the screen (§8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Refresh {
    /// Refetch (stale-while-revalidate) every time the screen appears.
    #[serde(default, skip_serializing_if = "crate::actions::is_false")]
    pub on_appear: bool,
    /// Invalidation keys this screen depends on; an `ActionResult.invalidate` or `refresh` action
    /// naming any of them refetches the screen if visible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
}

impl Screen {
    /// Adapts the screen to what the client declared (§9 rule 2): islands it does not implement are
    /// replaced by their (adapted) fallback. Every 1.0 component and action is known to every
    /// supported client, so nothing else changes in 1.0; components added in 1.x hook in here. Below
    /// 1.3 the `document` goes, and so do toolbar items that only `print`.
    pub fn for_client(mut self, caps: &Capabilities) -> Self {
        if !caps.supports(BuiVersion::V1_3) {
            self.document = None;
            self.toolbar.retain(|c| !prints(c));
        }
        for c in self
            .toolbar
            .iter_mut()
            .chain(self.body.iter_mut())
            .chain(self.footer.iter_mut())
        {
            adapt(c, caps);
        }
        self
    }

    /// Every component in toolbar, body and footer, depth first (including island fallbacks).
    pub fn walk(&self) -> Vec<&Component> {
        let mut out = Vec::new();
        let mut stack: Vec<&Component> = self
            .toolbar
            .iter()
            .chain(self.body.iter())
            .chain(self.footer.iter())
            .rev()
            .collect();
        while let Some(c) = stack.pop() {
            out.push(c);
            stack.extend(c.children().into_iter().rev());
        }
        out
    }
}

/// Fits a component tree to the client, recursively (§9 rule 2): undeclared islands and, below 1.2,
/// `embed`s become their fallback, below 1.4 a `progress` and below 1.6 `squares`, `stats` and a `day_chart` become a `text`, below 1.9 a `meter`
/// becomes a `progress` and a `transcript` a `text`, below 1.7
/// `pictures` become a `list` and what an option shows becomes one button under the choice, and BUI 1.1 additions are rewritten for 1.0 clients — a `menu` becomes its items as plain
/// buttons, a `check` row leading a `check` icon (or nothing). Props added in 1.1 (`row.badges`,
/// `row.indent`) and new icon names stay: older clients ignore them.
pub fn adapt(c: &mut Component, caps: &Capabilities) {
    let v1_0 = !caps.supports(BuiVersion::V1_1);
    let below_1_2 = !caps.supports(BuiVersion::V1_2);
    let below_1_4 = !caps.supports(BuiVersion::V1_4);
    let below_1_6 = !caps.supports(BuiVersion::V1_6);
    let below_1_7 = !caps.supports(BuiVersion::V1_7);
    let below_1_9 = !caps.supports(BuiVersion::V1_9);
    loop {
        let replacement = match c {
            Component::Meter(m) if below_1_9 => Component::Progress(Progress {
                id: m.id.clone(),
                value: m.value,
                max: m.max,
                label: Some(m.label.clone()),
                tone: m.tone,
                ..Progress::default()
            }),
            Component::Transcript(t) if below_1_9 => transcript_as_text(t),
            Component::Native(n) if !caps.has_island(n.island.kind()) => (*n.fallback).clone(),
            Component::Embed(e) if below_1_2 => (*e.fallback).clone(),
            Component::Menu(m) if v1_0 => menu_as_buttons(m),
            Component::Progress(p) if below_1_4 => progress_as_text(p),
            Component::Squares(s) if below_1_6 => plain_text(&s.id, s.label.clone()),
            Component::Stats(s) if below_1_6 => plain_text(
                &s.id,
                s.items
                    .iter()
                    .map(|i| format!("{} {}", i.value, i.label))
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
            Component::Pictures(p) if below_1_7 => pictures_as_list(p),
            Component::Choice(ch) if below_1_7 && is_1_7(ch) => plain_choice(ch),
            Component::DayChart(d) if below_1_6 => plain_text(
                &d.id,
                format!(
                    "{}: {}",
                    d.label,
                    d.days.iter().fold(0u64, |n, d| n.saturating_add(d.value))
                ),
            ),
            _ => break,
        };
        *c = replacement;
    }
    if v1_0 {
        match c {
            Component::Row(r) => downgrade_row(r),
            Component::List(l) => l.rows.iter_mut().for_each(downgrade_row),
            _ => {}
        }
    }
    for child in c.children_mut() {
        adapt(child, caps);
    }
}

/// Its lines and the open words below each other, without the times.
fn transcript_as_text(t: &Transcript) -> Component {
    let said: Vec<&str> = t
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .chain(t.open.as_deref())
        .collect();
    let text = if said.is_empty() {
        t.empty.clone().unwrap_or_else(|| t.label.clone())
    } else {
        said.join("\n")
    };
    plain_text(&t.id, text)
}

/// A button, icon button or link whose action is `print` without a fallback.
fn prints(c: &Component) -> bool {
    let action = match c {
        Component::Button(b) => &b.action,
        Component::IconButton(b) => &b.action,
        Component::Link(l) => &l.action,
        _ => return false,
    };
    matches!(action, crate::Action::Print { fallback: None })
}

fn menu_as_buttons(m: &Menu) -> Component {
    Component::VStack(Stack {
        id: m.id.clone(),
        spacing: Spacing::Xs,
        align: Align::Start,
        children: m
            .items
            .iter()
            .map(|i| {
                Component::Button(Button {
                    id: None,
                    label: i.label.clone(),
                    style: if i.destructive {
                        ButtonStyle::Destructive
                    } else {
                        ButtonStyle::Plain
                    },
                    action: i.action.clone(),
                    confirm: i.confirm.clone(),
                    icon: i.icon,
                    disabled: false,
                    a11y_label: None,
                })
            })
            .collect(),
        wrap: false,
    })
}

fn pictures_as_list(p: &Pictures) -> Component {
    Component::List(List {
        id: p.id.clone(),
        rows: p
            .items
            .iter()
            .map(|i| Row {
                title: i.title.clone(),
                leading: Some(RowLeading::Image {
                    url: i.image.clone(),
                    alt: String::new(),
                    large: false,
                }),
                action: Some(i.action.clone()),
                ..Row::default()
            })
            .collect(),
        ..List::default()
    })
}

fn is_1_7(ch: &Choice) -> bool {
    ch.style == ChoiceStyle::Pictures
        || ch
            .options
            .iter()
            .any(|o| o.image.is_some() || !o.shows.is_empty())
}

/// A choice without pictures and without what its options show. Their buttons do the same thing with
/// another value, so one of them stays, in words that fit every option.
fn plain_choice(ch: &Choice) -> Component {
    let button = ch
        .options
        .iter()
        .flat_map(|o| &o.shows)
        .find_map(|c| match c {
            Component::Button(b) => Some(Component::Button(Button {
                label: "Continue".into(),
                a11y_label: None,
                ..b.clone()
            })),
            _ => None,
        });
    let mut plain = ch.clone();
    if plain.style == ChoiceStyle::Pictures {
        plain.style = ChoiceStyle::Menu;
    }
    for o in &mut plain.options {
        o.image = None;
        o.shows.clear();
    }
    match button {
        None => Component::Choice(plain),
        Some(b) => Component::VStack(Stack {
            children: vec![Component::Choice(plain), b],
            ..Stack::default()
        }),
    }
}

fn plain_text(id: &Option<String>, text: String) -> Component {
    Component::Text(Text {
        id: id.clone(),
        text,
        ..Text::default()
    })
}

/// "24:59 · Focus": the texts of a `progress`, or the percentage (rounded down) when it has none.
fn progress_as_text(p: &Progress) -> Component {
    let texts: Vec<&str> = [&p.label, &p.caption]
        .into_iter()
        .flatten()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let text = if texts.is_empty() {
        let max = u128::from(p.max.max(1));
        format!("{}%", u128::from(p.value).min(max) * 100 / max)
    } else {
        texts.join(" · ")
    };
    Component::Text(Text {
        id: p.id.clone(),
        text,
        tone: match p.tone {
            None | Some(Tone::Info) => TextTone::Default,
            Some(Tone::Neutral) => TextTone::Secondary,
            Some(Tone::Positive) => TextTone::Positive,
            Some(Tone::Warning) => TextTone::Warning,
            Some(Tone::Danger) => TextTone::Danger,
        },
        ..Text::default()
    })
}

fn downgrade_row(r: &mut Row) {
    if let Some(RowLeading::Check { checked, .. }) = &r.leading {
        r.leading = checked.then_some(RowLeading::Icon { icon: Icon::Check });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        components::Banner,
        islands::{GridLocatorProps, Island, IslandKind, Native},
    };
    use serde_json::json;

    fn locator() -> Component {
        Component::Native(Native {
            id: Some("map".into()),
            island: Island::GridLocator(GridLocatorProps { x: 0, y: 0 }),
            fallback: Box::new(Component::Banner(Banner {
                id: None,
                tone: Tone::Info,
                title: None,
                text: "Tile 0, 0".into(),
                button: None,
            })),
        })
    }

    fn screen() -> Screen {
        Screen {
            bui: crate::BUI_VERSION.into(),
            id: "t".into(),
            route: "/t".into(),
            title: None,
            presentation: Presentation::Push,
            detents: vec![],
            refresh: None,
            toolbar: vec![],
            body: vec![Component::VStack(Stack {
                children: vec![locator()],
                ..Stack::default()
            })],
            footer: vec![],
            document: None,
        }
    }

    #[test]
    fn meters_and_transcripts_have_plainer_forms_below_1_9() {
        use crate::build::{meter, transcript};
        let mut caps = Capabilities::full();
        caps.version = BuiVersion::V1_8;
        let mut m = meter("How loud it is", 60).into();
        adapt(&mut m, &caps);
        assert!(matches!(&m, Component::Progress(p) if p.value == 60 && p.max == 100));
        let line = |t: &str| ("2026-12-31T09:05:00Z".to_owned(), t.to_owned());
        let mut t = transcript("Said", [line("One."), line("Two.")])
            .open("and")
            .into();
        adapt(&mut t, &caps);
        assert!(matches!(&t, Component::Text(t) if t.text == "One.\nTwo.\nand"));
        let mut none = transcript("Said", []).empty("Nothing yet.").into();
        adapt(&mut none, &caps);
        assert!(matches!(&none, Component::Text(t) if t.text == "Nothing yet."));
    }

    #[test]
    fn undeclared_islands_become_their_fallback() {
        let s = screen().for_client(&Capabilities::baseline());
        let v = serde_json::to_value(&s.body[0]).unwrap();
        assert_eq!(
            v["children"][0],
            json!({ "type": "banner", "tone": "info", "text": "Tile 0, 0" })
        );
        assert!(s.walk().iter().all(|c| c.is_core()));
    }

    #[test]
    fn declared_islands_are_kept() {
        let mut caps = Capabilities::baseline();
        caps.islands.insert(IslandKind::GridLocator);
        assert_eq!(screen().for_client(&caps), screen());
    }

    #[test]
    fn walk_visits_every_component_in_order() {
        let mut s = screen();
        s.footer.push(Component::Text(Text {
            text: "f".into(),
            ..Text::default()
        }));
        let names: Vec<_> = s.walk().iter().map(|c| c.type_name()).collect();
        assert_eq!(names, ["vstack", "native", "banner", "text"]);
    }

    #[test]
    fn one_oh_clients_get_menus_as_buttons_and_checks_as_icons() {
        use crate::build::*;
        let screen = Screen::push("t", "/t")
            .toolbar(ui![menu(
                "More",
                vec![
                    menu_item("Rename", Action::navigate("/rename")),
                    menu_item("Delete", Action::call("x.delete")).destructive(),
                ]
            )])
            .body(ui![list(vec![
                row("Open")
                    .check(false, Action::call("x.complete"))
                    .indent(1),
                row("Done").check(true, Action::call("x.reopen")),
            ])]);

        let full = screen.clone().for_client(&Capabilities::full());
        assert_eq!(full, screen);

        let old = screen.for_client(&Capabilities::baseline());
        let Component::VStack(buttons) = &old.toolbar[0] else {
            panic!("menu not rewritten: {:?}", old.toolbar[0]);
        };
        let styles: Vec<_> = buttons
            .children
            .iter()
            .map(|c| match c {
                Component::Button(b) => (b.label.as_str(), b.style),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            styles,
            [
                ("Rename", ButtonStyle::Plain),
                ("Delete", ButtonStyle::Destructive)
            ]
        );
        let Component::List(l) = &old.body[0] else {
            panic!()
        };
        assert_eq!(l.rows[0].leading, None);
        assert_eq!(
            l.rows[0].indent, 1,
            "1.1 props stay: older clients ignore them"
        );
        assert_eq!(
            l.rows[1].leading,
            Some(RowLeading::Icon { icon: Icon::Check })
        );
    }

    #[test]
    fn clients_below_1_7_can_still_choose_and_go_on() {
        use crate::build::*;
        let screen = Screen::push("t", "/t").body(ui![
            form(
                "f",
                ui![choice(
                    "days",
                    "How long",
                    vec![
                        option("7", "7 days")
                            .shows(ui![button("Add 7 days", Action::submit("x.add"))]),
                        option("14", "14 days")
                            .shows(ui![button("Add 14 days", Action::submit("x.add"))]),
                    ]
                )
                .value("7")]
            ),
            pictures([picture(
                "https://x.test/a.webp",
                "Pots",
                Action::navigate("/a")
            )]),
        ]);
        assert_eq!(screen.clone().for_client(&Capabilities::full()), screen);
        let mut caps = Capabilities::baseline();
        caps.version = BuiVersion::V1_6;
        let old = screen.for_client(&caps);
        let names: Vec<_> = old.walk().iter().map(|c| c.type_name()).collect();
        assert_eq!(names, ["form", "vstack", "choice", "button", "list"]);
        let text = serde_json::to_string(&old).unwrap();
        assert!(
            text.contains("Continue") && !text.contains("shows"),
            "{text}"
        );
    }

    #[test]
    fn clients_below_1_2_get_embeds_as_their_fallback() {
        use crate::build::*;
        let screen = Screen::push("t", "/t").body(ui![embed(
            "/pages/blocks/tips",
            link("Tips", Action::navigate("/pages/tips")),
        )]);
        assert_eq!(screen.clone().for_client(&Capabilities::full()), screen);
        let mut caps = Capabilities::baseline();
        caps.version = BuiVersion::V1_1;
        let old = screen.for_client(&caps);
        assert!(matches!(&old.body[0], Component::Link(l) if l.label == "Tips"));
    }

    #[test]
    fn clients_below_1_3_get_no_document_and_no_print_button() {
        use crate::build::*;
        let screen = Screen::push("t", "/t")
            .document(Document {
                paper: Paper::A4,
                look: DocumentLook::Paper,
                file_name: Some("CV".into()),
            })
            .toolbar(ui![
                icon_button(
                    Icon::Share,
                    "Share",
                    Action::share("https://x.example/a", None)
                ),
                icon_button(Icon::Print, "Print", Action::print()),
            ])
            .body(ui![hstack(ui![
                badge("Rust", crate::Tone::Neutral),
                badge("SQL", crate::Tone::Neutral)
            ])
            .wrap()]);
        screen.validate(&crate::fixtures::policy()).unwrap();
        assert_eq!(screen.clone().for_client(&Capabilities::full()), screen);
        let mut caps = Capabilities::baseline();
        caps.version = BuiVersion::V1_2;
        let old = screen.for_client(&caps);
        assert_eq!(old.document, None);
        assert_eq!(old.toolbar.len(), 1);
        assert!(matches!(&old.body[0], Component::HStack(s) if s.wrap));
    }

    #[test]
    fn clients_below_1_6_get_squares_and_stats_as_text() {
        use crate::{build::*, ui};
        let screen = Screen::push("t", "/t").body(ui![
            squares("14 of 30 days left", 14, 30).id("life"),
            stats([stat(48, "people opened it"), stat(9, "tapped your link")]),
            day_chart(
                "Tiles going up",
                [("Mon".to_owned(), 2), ("Tue".to_owned(), 3)],
                "Mon",
                "Today"
            ),
        ]);
        let mut caps = Capabilities::full();
        assert_eq!(screen.clone().for_client(&caps).body, screen.body);
        caps.version = BuiVersion::V1_5;
        assert_eq!(
            screen.for_client(&caps).body,
            ui![
                text("14 of 30 days left").id("life"),
                text("48 people opened it · 9 tapped your link"),
                text("Tiles going up: 5"),
            ]
        );
    }

    #[test]
    fn clients_below_1_4_get_progress_as_text() {
        use crate::build::*;
        let screen = Screen::push("t", "/t").body(ui![card(ui![
            progress(1499, 1500)
                .ring()
                .label("24:59")
                .caption("Focus")
                .tone(Tone::Danger)
                .id("timer"),
            progress(2, 3),
            progress(9, 3).label(" "),
        ])]);
        screen.validate(&crate::fixtures::policy()).unwrap();
        assert_eq!(screen.clone().for_client(&Capabilities::full()), screen);
        for version in [BuiVersion::V1_0, BuiVersion::V1_3] {
            let mut caps = Capabilities::baseline();
            caps.version = version;
            let old = screen.clone().for_client(&caps);
            assert!(old.walk().iter().all(|c| c.is_core()));
            assert_eq!(
                serde_json::to_value(&old.body[0]).unwrap()["children"],
                json!([
                    { "type": "text", "id": "timer", "text": "24:59 · Focus", "style": "body", "tone": "danger" },
                    { "type": "text", "text": "66%", "style": "body", "tone": "default" },
                    { "type": "text", "text": "100%", "style": "body", "tone": "default" },
                ])
            );
        }
    }

    #[test]
    fn document_file_names_are_short_plain_text() {
        use crate::build::*;
        let long = "x".repeat(crate::MAX_FILE_NAME_CHARS + 1);
        for bad in ["", " ", "a\u{7}b", long.as_str()] {
            let s = Screen::push("t", "/t").document(Document {
                paper: Paper::A4,
                look: DocumentLook::Screen,
                file_name: Some(bad.to_owned()),
            });
            assert!(s.validate(&crate::fixtures::policy()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn embeds_need_a_route_and_a_core_fallback() {
        use crate::build::*;
        let bad = Screen::push("t", "/t").body(ui![
            embed("no-slash", text("x")),
            embed("/ok", embed("/nested", text("y"))),
        ]);
        let issues = bad.validate(&crate::fixtures::policy()).unwrap_err();
        let text = format!("{issues:?}");
        assert!(text.contains("route"), "{text}");
        assert!(text.contains("core components, not embed"), "{text}");
    }
}
