//! Conformance fixtures (`bui/docs/server-driven-ui.md` §14), written to `bui/contracts/bui-fixtures/` by
//! `bui-contracts` ([`crate::contracts`]).
//!
//! Each fixture is one JSON document — a [`Screen`], an [`ActionResult`] or a [`Theme`] — and
//! `index.json` lists them with their kind and a short description of the expected rendering or
//! behaviour. Every client decodes and renders all of them in its conformance tests.
//!
//! Fixtures with `conforms: false` (`compat.*`) deliberately do **not** match `bui.schema.json`: they
//! simulate a newer server and check the forward-compatibility rules (§9 rule 3).

use serde_json::{Value, json};

use crate::{
    BUI_VERSION, Theme,
    build::*,
    islands::{
        AudioProps, ColourPickerProps, EditorFieldKind, EditorImages, EditorTool, GridLocatorProps,
        ImageUploadProps, SignInProps, SignInProvider, TilePreviewProps,
    },
    result::ActionResult,
    theme::CoinTokens,
    validate::Policy,
};

/// The kind of document a fixture holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    Screen,
    ActionResult,
    Theme,
}

impl FixtureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::ActionResult => "action_result",
            Self::Theme => "theme",
        }
    }
}

/// One conformance fixture.
#[derive(Debug, Clone, PartialEq)]
pub struct Fixture {
    /// `group.name`, e.g. `component.text`; also the file stem.
    pub name: &'static str,
    pub kind: FixtureKind,
    /// `false` for forward-compatibility fixtures that do not match the 1.0 schema.
    pub conforms: bool,
    /// Expected rendering / behaviour, for humans writing the client test.
    pub description: &'static str,
    pub document: Value,
    /// The BUI version that introduced what this fixture exercises. A renderer that implements an
    /// older version renders it by the §9 fallback rules instead.
    pub since: &'static str,
}

impl Fixture {
    fn since(mut self, version: &'static str) -> Self {
        self.since = version;
        self
    }
}

impl Fixture {
    pub fn file_name(&self) -> String {
        format!("{}.json", self.name)
    }
}

/// Validation policy the fixtures satisfy (media on the reserved `.test` domain, over `https`).
pub fn policy() -> Policy {
    Policy {
        max_document_bytes: 100_000,
        insecure_media_hosts: Vec::new(),
    }
}

/// The manifest written as `index.json`.
pub fn index(fixtures: &[Fixture]) -> Value {
    json!({
        "bui": BUI_VERSION,
        "format": "Each entry names a JSON file in this directory holding one BUI document of the given kind \
                   (screen, action_result or theme). Renderers decode and render every screen, feed every \
                   action_result to their result handler and apply the theme, then compare with the \
                   description (and their own snapshots). Fixtures with conforms=false simulate a newer server: \
                   they do not match bui.schema.json and must still decode leniently and follow the fallback \
                   rules. Media URLs use the reserved .test domain: stub them and show the placeholder.",
        "fixtures": fixtures.iter().map(|f| json!({
            "name": f.name,
            "file": f.file_name(),
            "kind": f.kind.as_str(),
            "conforms": f.conforms,
            "description": f.description,
            "since": f.since,
        })).collect::<Vec<_>>(),
    })
}

const CDN: &str = "https://cdn.baldosa.test";

fn img(listing: u32, size: u32) -> String {
    format!("{CDN}/l/00000000-0000-7000-8000-{listing:012}/i/1/{size}.webp")
}

fn colour(s: &str) -> Colour {
    Colour(s.to_owned())
}

fn screen(name: &str, title: &str) -> Screen {
    Screen::push(name, format!("/dev/gallery/{name}")).title(title)
}

fn doc<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn fx(name: &'static str, description: &'static str, s: Screen) -> Fixture {
    Fixture {
        name,
        kind: FixtureKind::Screen,
        conforms: true,
        description,
        document: doc(&s),
        since: crate::BUI_BASELINE,
    }
}

fn result(name: &'static str, description: &'static str, r: ActionResult) -> Fixture {
    Fixture {
        name,
        kind: FixtureKind::ActionResult,
        conforms: true,
        description,
        document: doc(&r),
        since: crate::BUI_BASELINE,
    }
}

fn compat(
    name: &'static str,
    kind: FixtureKind,
    description: &'static str,
    document: Value,
) -> Fixture {
    Fixture {
        name,
        kind,
        conforms: false,
        description,
        document,
        since: crate::BUI_BASELINE,
    }
}

fn fallback_banner(text: &str) -> Banner {
    banner(Tone::Warning, text)
}

fn image_upload_props(value: Vec<String>) -> ImageUploadProps {
    ImageUploadProps {
        name: "image_ids".into(),
        label: "Pictures".into(),
        value,
        min: 1,
        max: 10,
        min_crop_px: 256,
        max_bytes: 26_214_400,
        accepted_types: vec!["image/jpeg".into(), "image/png".into(), "image/webp".into()],
    }
}

/// Every fixture, in a stable order.
pub fn all() -> Vec<Fixture> {
    let mut out = Vec::new();
    out.extend(components());
    out.extend(islands());
    out.extend(actions());
    out.extend(results());
    out.extend(states());
    out.extend(screens());
    out.push(Fixture {
        name: "theme",
        kind: FixtureKind::Theme,
        conforms: true,
        description: "Brand tokens: accent #E8590C (light) / #FF8A3D (dark) as the tint colour, 12 dp corner radius \
                      on cards, sheets and buttons, coins written as `300 coins` \
                      (\"1 coin\").",
        document: doc(&theme()),
        since: crate::BUI_BASELINE,
    });
    out.extend(compat_fixtures());
    out
}

/// The example theme used by the `theme` fixture.
pub fn theme() -> Theme {
    Theme {
        bui: BUI_VERSION.into(),
        version: 1,
        accent: colour("#E8590C"),
        accent_dark: colour("#FF8A3D"),
        corner_radius_dp: 12,
        coin: CoinTokens {
            symbol: "¢".into(),
            name_singular: "coin".into(),
            name_plural: "coins".into(),
        },
    }
}

fn components() -> Vec<Fixture> {
    vec![
        fx(
            "component.vstack",
            "Three vstacks one after another: spacing none / m / xl (gaps grow), and a centre-aligned stack whose \
             two short texts are horizontally centred.",
            screen("component.vstack", "vstack").body(ui![
                vstack(ui![text("None 1"), text("None 2")]).spacing(Spacing::None),
                vstack(ui![text("Medium 1"), text("Medium 2")]),
                vstack(ui![text("Extra large 1"), text("Extra large 2")]).spacing(Spacing::Xl),
                vstack(ui![text("Centred"), caption("Also centred")]).align(Align::Centre),
            ]),
        ),
        fx(
            "component.hstack",
            "A row with an avatar, a name and a badge side by side, vertically centred, small gaps; then an \
             end-aligned hstack with two buttons.",
            screen("component.hstack", "hstack").body(ui![
                hstack(ui![
                    avatar("Ana Pérez").size(AvatarSize::Small),
                    text("Ana Pérez"),
                    badge("Owner", Tone::Info)
                ])
                .spacing(Spacing::S)
                .align(Align::Centre),
                hstack(ui![
                    button("Cancel", Action::dismiss()).plain(),
                    button("Done", Action::dismiss()).primary()
                ])
                .align(Align::End),
            ]),
        ),
        fx(
            "component.hstack_wrap",
            "BUI 1.3. Eight badges in a row that flows onto a second line when the screen is too narrow, with small \
             gaps both ways. Older clients ignore wrap (the web wraps either way).",
            screen("component.hstack_wrap", "hstack wrap").body(ui![
                hstack(
                    ["Rust", "PostgreSQL", "TypeScript", "React", "Swift", "Kubernetes", "Terraform", "Go"]
                        .into_iter()
                        .map(|t| badge(t, Tone::Neutral).into())
                        .collect()
                )
                .spacing(Spacing::S)
                .wrap(),
            ]),
        )
        .since("1.3"),
        fx(
            "component.section",
            "Two grouped sections: \"Listing\" with two texts and footer text \"Shown on the tile sheet.\" \
             below the group; then an untitled section with one row.",
            screen("component.section", "section").body(ui![
                section(
                    "Listing",
                    ui![text("Ehsan's bakery"), caption("Fresh bread daily")]
                )
                .footer("Shown on the tile sheet."),
                group(ui![row("Untitled section row")]),
            ]),
        ),
        fx(
            "component.list",
            "A list of three rows: an icon row with trailing coins (+300 coins, positive sign shown), a picture row with a \
             trailing badge, and a colour row with a disclosure chevron that navigates to /tile/3/-4.",
            screen("component.list", "list").body(ui![list(vec![
                row("Voucher redeemed")
                    .subtitle("WELCOME-2026")
                    .icon(Icon::Ticket)
                    .trailing_value(DisplayValue::coins(300)),
                row("Ehsan's bakery")
                    .subtitle("Tile 3, -4")
                    .leading(RowLeading::Image {
                        url: img(1, 64),
                        alt: "Bakery tile".into(),
                        large: false,
                    })
                    .trailing(RowTrailing::Badge {
                        text: "Active".into(),
                        tone: Tone::Positive
                    }),
                row("Tile 3, -4")
                    .leading(RowLeading::Colour {
                        colour: colour("#E8590C")
                    })
                    .action(Action::navigate("/tile/3/-4")),
            ])
            .id("history")]),
        ),
        fx(
            "component.row",
            "Standalone rows: title only; title + subtitle + trailing secondary text; an avatar row (initials \"AP\") \
             opening https://example.org with an external-link mark; a row with an explicit accessible label.",
            screen("component.row", "row").body(ui![
                row("Title only"),
                row("Rented until")
                    .subtitle("Tile 3, -4")
                    .trailing_text("24 Dec"),
                row("Ana Pérez")
                    .leading(RowLeading::Avatar {
                        name: "Ana Pérez".into(),
                        url: None
                    })
                    .action(Action::open_url("https://example.org")),
                row("Sessions")
                    .icon(Icon::Lock)
                    .trailing_text("3")
                    .a11y_label("Sessions: 3 active"),
            ]),
        ),
        fx(
            "component.spacer",
            "An hstack with \"Left\" at the start and \"Right\" pushed to the end by a flexible spacer.",
            screen("component.spacer", "spacer").body(ui![hstack(ui![
                text("Left"),
                spacer(),
                text("Right")
            ])]),
        ),
        fx(
            "component.divider",
            "Two texts separated by a thin horizontal line.",
            screen("component.divider", "divider").body(ui![
                text("Above"),
                divider(),
                text("Below")
            ]),
        ),
        fx(
            "component.card",
            "Two cards: one with a headline and body text; one tappable as a whole (button semantics) that navigates \
             to /wallet.",
            screen("component.card", "card").body(ui![
                card(ui![headline("Ehsan's bakery"), text("Open 8:00–14:00")]),
                card(ui![headline("Wallet"), coin_amount(1250)])
                    .action(Action::navigate("/wallet")),
            ]),
        ),
        fx(
            "component.text",
            "One text per style (title, headline, body, callout, caption, mono) then one per tone (default, secondary, \
             positive, warning, danger), using native type scale and semantic colours.",
            screen("component.text", "text").body(ui![
                text("Title").style(TextStyle::Title),
                text("Headline").style(TextStyle::Headline),
                text("Body"),
                text("Callout").style(TextStyle::Callout),
                text("Caption").style(TextStyle::Caption),
                text("Mono 0123456789").style(TextStyle::Mono),
                text("Default tone"),
                text("Secondary tone").tone(TextTone::Secondary),
                text("Positive tone").tone(TextTone::Positive),
                text("Warning tone").tone(TextTone::Warning),
                text("Danger tone").tone(TextTone::Danger),
            ]),
        ),
        fx(
            "component.rich_text",
            "One paragraph: \"Read the \" + **rules** (bold) + \" and \" + *privacy notice* (italic, a link opening \
             https://example.org/privacy after showing the destination) + \". Questions? \" + \"Contact us\" (a link \
             navigating to /me). Markup characters like <b> and ** appear literally.",
            screen("component.rich_text", "rich_text").body(ui![rich_text(vec![
                span("Read the "),
                span("rules").bold(),
                span(" and "),
                span("privacy notice")
                    .italic()
                    .link(Action::open_url("https://example.org/privacy")),
                span(". Questions? "),
                span("Contact us").link(Action::navigate("/me")),
                span(" Literal <b>tags</b> and **stars**."),
            ])]),
        ),
        fx(
            "component.rich_text_code",
            "One paragraph: \"Run \" + just dev (fixed-width code) + \", not \" + ~~make~~ (crossed out). Clients below 1.5 \
             show the same words as plain text.",
            screen("component.rich_text_code", "rich_text: code, strike").body(ui![rich_text(vec![
                span("Run "),
                span("just dev").code(),
                span(", not "),
                span("make").strike(),
            ])]),
        )
        .since("1.5"),
        fx(
            "component.image",
            "Three images: square (1:1, orange placeholder while loading), wide (16:9) and original ratio; all with \
             alt text; the last is decorative (empty alt, hidden from assistive technology).",
            screen("component.image", "image").body(ui![
                image(img(1, 256), "Bakery storefront").placeholder(colour("#E8590C")),
                image(img(2, 1024), "Street view").aspect(Aspect::Wide),
                image(img(3, 1024), "").aspect(Aspect::Original),
            ]),
        ),
        fx(
            "component.badge",
            "Five badges in an hstack, one per tone: neutral, info, positive, warning, danger.",
            screen("component.badge", "badge").body(ui![hstack(ui![
                badge("Neutral", Tone::Neutral),
                badge("Info", Tone::Info),
                badge("Active", Tone::Positive),
                badge("Expiring", Tone::Warning),
                badge("Hidden", Tone::Danger),
            ])
            .spacing(Spacing::Xs)]),
        ),
        fx(
            "component.avatar",
            "Avatars: small/medium/large with initials \"AP\" (no URL), then a medium avatar with a picture.",
            screen("component.avatar", "avatar").body(ui![hstack(ui![
                avatar("Ana Pérez").size(AvatarSize::Small),
                avatar("Ana Pérez"),
                avatar("Ana Pérez").size(AvatarSize::Large),
                avatar("Ehsan").url(img(4, 64)),
            ])]),
        ),
        fx(
            "component.key_value",
            "Label/value pairs formatted natively: text, number with grouping (12,345), coins (300 coins), date only, \
             date and time, relative time, and a colour (swatch + #E8590C). Times are UTC instants shown in the \
             device time zone.",
            screen("component.key_value", "key_value").body(ui![key_value([
                ("Owner".to_owned(), DisplayValue::text("Ana Pérez")),
                ("Views".to_owned(), DisplayValue::number(12_345)),
                ("Price".to_owned(), DisplayValue::coins(300)),
                (
                    "Rented until".to_owned(),
                    DisplayValue::datetime("2026-12-24T00:00:00Z", DateStyle::Date)
                ),
                (
                    "Created".to_owned(),
                    DisplayValue::datetime("2026-11-30T14:05:00Z", DateStyle::DateTime)
                ),
                (
                    "Updated".to_owned(),
                    DisplayValue::datetime("2026-11-29T09:00:00Z", DateStyle::Relative)
                ),
                (
                    "Accent".to_owned(),
                    DisplayValue::Colour {
                        value: colour("#E8590C")
                    }
                ),
            ])]),
        ),
        fx(
            "component.coin_amount",
            "Coin amounts with the theme's noun: 1,250 coins as a title; +300 coins positive and signed; −120 coins danger and \
             signed; 0 coins plain.",
            screen("component.coin_amount", "coin_amount").body(ui![
                coin_amount(1250).style(TextStyle::Title),
                coin_amount(300).tone(TextTone::Positive).signed(),
                coin_amount(-120).tone(TextTone::Danger).signed(),
                coin_amount(0),
            ]),
        ),
        fx(
            "component.colour_swatch",
            "Two swatches: #E8590C labelled \"Accent\", and #1C7ED6 showing its hex code as the label.",
            screen("component.colour_swatch", "colour_swatch").body(ui![
                colour_swatch(colour("#E8590C")).label("Accent"),
                colour_swatch(colour("#1C7ED6")),
            ]),
        ),
        fx(
            "component.empty_state",
            "Centred empty state: wallet icon, title \"No transactions yet\", message, and a primary \"Redeem a \
             voucher\" button navigating to /wallet/redeem.",
            screen("component.empty_state", "empty_state").body(ui![empty_state(
                "No transactions yet"
            )
            .icon(Icon::Wallet)
            .message("Redeem a voucher to get your first coins.")
            .button(button("Redeem a voucher", Action::navigate("/wallet/redeem")).primary())]),
        ),
        fx(
            "component.banner",
            "Four banners: neutral (no tone colour), info with a title, warning with a \"Renew\" button, danger.",
            screen("component.banner", "banner").body(ui![
                banner(Tone::Neutral, "Neutral notice."),
                banner(Tone::Info, "Rentals renew from 3 days before expiry.")
                    .title("Did you know?"),
                banner(Tone::Warning, "Your rental ends in 2 days.")
                    .button(button("Renew", Action::navigate("/rent/3/-4"))),
                banner(Tone::Danger, "Not enough coins."),
            ]),
        ),
        fx(
            "component.text_field",
            "A form with text fields: required title (max 80, help text, prefilled), email keyboard with no \
             autocapitalisation, URL keyboard with a pattern (https only) and placeholder, number keyboard, \
             and a voucher code field with character capitalisation and min length 4.",
            screen("component.text_field", "text_field").body(ui![form(
                "f",
                ui![
                    text_field("title", "Title")
                        .required()
                        .max_len(80)
                        .value("Ehsan's bakery")
                        .help("Up to 80 characters."),
                    text_field("email", "Email")
                        .keyboard(Keyboard::Email)
                        .autocapitalise(Autocapitalise::None),
                    text_field("link_url", "Link")
                        .keyboard(Keyboard::Url)
                        .autocapitalise(Autocapitalise::None)
                        .placeholder("https://")
                        .max_len(500)
                        .pattern("^https://.+$", "Links must start with https://."),
                    text_field("count", "Count").keyboard(Keyboard::Number),
                    text_field("code", "Voucher code")
                        .autocapitalise(Autocapitalise::Characters)
                        .min_len(4),
                ]
            )]),
        ),
        fx(
            "component.text_area",
            "A form with a 6-line text area (max 2,000 characters, placeholder) and a words-capitalised area without \
             a line hint.",
            screen("component.text_area", "text_area").body(ui![form(
                "f",
                ui![
                    text_area("description", "Description")
                        .lines(6)
                        .max_len(2000)
                        .placeholder("What is it about?"),
                    text_area("contact", "Contact").autocapitalise(Autocapitalise::Words),
                ]
            )]),
        ),
        fx(
            "component.choice",
            "Three required choices: segmented (7/30/90 days, 30 selected), list with detail prices (nothing \
             selected) and a menu.",
            screen("component.choice", "choice").body(ui![form(
                "f",
                ui![
                    choice(
                        "days",
                        "Duration",
                        vec![
                            option("7", "7 days"),
                            option("30", "30 days"),
                            option("90", "90 days")
                        ]
                    )
                    .style(ChoiceStyle::Segmented)
                    .value("30")
                    .required(),
                    choice(
                        "plan",
                        "Plan",
                        vec![
                            option("7", "7 days").detail("70 coins"),
                            option("30", "30 days").detail("300 coins")
                        ]
                    )
                    .required(),
                    choice(
                        "reason",
                        "Reason",
                        vec![
                            option("spam", "Spam"),
                            option("abuse", "Abuse"),
                            option("other", "Other")
                        ]
                    )
                    .style(ChoiceStyle::Menu),
                ]
            )]),
        ),
        fx(
            "component.toggle",
            "A form with two switches: \"Email reminders\" on, \"Show on map\" off.",
            screen("component.toggle", "toggle").body(ui![form(
                "f",
                ui![
                    toggle("reminders", "Email reminders", true),
                    toggle("visible", "Show on map", false)
                ]
            )]),
        ),
        fx(
            "component.stepper",
            "A form with a stepper \"Days\" at 30 within 1–365 (step 1) and \"Copies\" at 10 within 0–100 (step 5).",
            screen("component.stepper", "stepper").body(ui![form(
                "f",
                ui![
                    stepper("days", "Days", 1, 365, 30),
                    stepper("copies", "Copies", 0, 100, 10).step(5),
                ]
            )]),
        ),
        fx(
            "component.hidden",
            "Nothing visible except the \"Save\" button; submitting sends {\"rental_id\":\"r-1\",\"x\":3,\"agree\":true,\
             \"tags\":[\"a\",\"b\"]} to /v1/ui/actions/listing.save.",
            screen("component.hidden", "hidden").body(ui![form(
                "f",
                ui![
                    hidden("rental_id", "r-1"),
                    hidden("x", 3),
                    hidden("agree", true),
                    hidden("tags", vec!["a".to_owned(), "b".to_owned()]),
                    button("Save", Action::submit("listing.save")).primary(),
                ]
            )]),
        ),
        fx(
            "component.button",
            "Buttons in each style (primary, secondary, destructive, plain), one with a leading icon, one with an \
             accessible label, and a destructive button that first shows a confirmation dialog (title, message, \
             \"Hide\" in destructive style, \"Cancel\").",
            screen("component.button", "button").body(ui![
                button("Primary", Action::dismiss()).primary(),
                button("Secondary", Action::dismiss()),
                button("Destructive", Action::dismiss()).destructive(),
                button("Plain", Action::dismiss()).plain(),
                button("Share", Action::share("https://baldosa.test/@3,-4", None))
                    .icon(Icon::Share),
                button("×", Action::dismiss()).a11y_label("Close"),
                button(
                    "Hide listing",
                    Action::call("admin.listing.hide").param("listing_id", "l-1")
                )
                .destructive()
                .confirm(
                    confirm("Hide this listing?", "Hide", "Cancel")
                        .message("It disappears from the grid until unhidden.")
                        .destructive()
                ),
            ]),
        ),
        fx(
            "component.icon_button",
            "A toolbar with share and close icon buttons (labels are accessible names / tooltips), and in the body a \
             delete icon button with a confirmation dialog.",
            screen("component.icon_button", "icon_button")
                .toolbar(ui![
                    icon_button(
                        Icon::Share,
                        "Share",
                        Action::share("https://baldosa.test/@3,-4", Some("My tile".into()))
                    ),
                    icon_button(Icon::Close, "Close", Action::dismiss()),
                ])
                .body(ui![icon_button(
                    Icon::Delete,
                    "Delete",
                    Action::call("session.revoke").param("session_id", "s-1")
                )
                .confirm(
                    confirm("End this session?", "End session", "Cancel").destructive()
                )]),
        ),
        fx(
            "component.link",
            "Two inline links: \"Terms\" (opens https://example.org/terms after showing the destination) and \"Your \
             profile\" (navigates to /me).",
            screen("component.link", "link").body(ui![hstack(ui![
                link("Terms", Action::open_url("https://example.org/terms")),
                link("Your profile", Action::navigate("/me")).id("profile-link"),
            ])]),
        ),
        fx(
            "component.form",
            "A form with a required display name field (value \"Ana\") and a primary \"Save\" button; Return in the \
             field submits too (form.submit). Submitting POSTs {\"display_name\": \"Ana\"} to \
             /v1/ui/actions/profile.update with an idempotency key.",
            screen("component.form", "form").body(ui![form(
                "profile",
                ui![
                    text_field("display_name", "Display name")
                        .required()
                        .max_len(50)
                        .value("Ana"),
                    button("Save", Action::submit("profile.update")).primary(),
                ]
            )
            .on_submit(Action::submit("profile.update"))]),
        ),
        fx(
            "component.menu",
            "BUI 1.1. A toolbar ⋯ button (accessible name \"Project menu\") opens a menu: \"Rename\" (navigates to \
             /todos/projects/7/rename as a sheet), colour items with the current one (\"Blue\") ticked, and a \
             destructive \"Delete project\" that asks for confirmation before calling todos.project.delete. A 1.0 \
             client gets the items as plain buttons.",
            screen("component.menu", "menu").toolbar(ui![menu(
                "Project menu",
                vec![
                    menu_item(
                        "Rename",
                        Action::navigate_as("/todos/projects/7/rename", Presentation::Sheet)
                    )
                    .icon(Icon::Edit),
                    menu_item(
                        "Blue",
                        Action::call("todos.project.update").param("colour", "blue")
                    )
                    .checked(true),
                    menu_item(
                        "Green",
                        Action::call("todos.project.update").param("colour", "green")
                    ),
                    menu_item(
                        "Delete project",
                        Action::call("todos.project.delete").param("id", "7")
                    )
                    .icon(Icon::Delete)
                    .destructive()
                    .confirm(confirm("Delete this project?", "Delete", "Cancel").destructive()),
                ]
            )]),
        )
        .since("1.1"),
        fx(
            "component.embed",
            "BUI 1.2. A heading \"Add your listing\", then the body of the screen at /pages/blocks/listing-tips fetched \
             from the same API and drawn in place (a skeleton while it loads). If it cannot be loaded, or the client \
             does not implement 1.2, the fallback: a link \"What a listing gets you\" that navigates to \
             /pages/listing/features.",
            screen("component.embed", "embed").body(ui![
                text("Add your listing").style(TextStyle::Headline),
                embed(
                    "/pages/blocks/listing-tips",
                    link(
                        "What a listing gets you",
                        Action::navigate("/pages/listing/features")
                    ),
                )
                .id("listing-tips"),
            ]),
        )
        .since("1.2"),
        fx(
            "component.progress",
            "BUI 1.4. Five progress indicators. Two rings that fill clockwise from the top: one all but full in the \
             danger colour with \"24:59\" large in the middle and \"Focus\" small under it; one a quarter full in \
             the accent colour without texts. Three bars: 3 of 8 in the positive colour with \"Glasses of water\" \
             on the left and \"3 of 8\" on the right above it; an empty one with every default; and one whose value \
             is above its max, drawn full in the warning colour with \"Over budget\" on the left. Clients without \
             1.4 get a text instead: the label and caption joined by \" · \", or the percentage.",
            screen("component.progress", "progress").body(ui![
                progress(1499, 1500)
                    .ring()
                    .label("24:59")
                    .caption("Focus")
                    .tone(Tone::Danger)
                    .id("timer"),
                progress(25, 100).ring(),
                progress(3, 8)
                    .label("Glasses of water")
                    .caption("3 of 8")
                    .tone(Tone::Positive),
                progress(0, 100),
                progress(130, 100).label("Over budget").tone(Tone::Warning),
            ]),
        )
        .since("1.4"),
        fx(
            "component.squares",
            "BUI 1.6. Days 15 to a line: 14 lit and 7 brighter ones of 30. A thin line of 30 with 26 lit. Eight larger \
             squares, 3 lit. A block of ten by ten, 62 lit. The words are the accessible names; clients without 1.6 \
             show them as text.",
            screen("component.squares", "squares").body(ui![
                squares("14 days left, 7 more", 14, 30).added(7).id("life"),
                squares("26 of 30 days left", 26, 30).style(SquaresStyle::Line),
                squares("3 of 8 people", 3, 8).style(SquaresStyle::Each),
                squares("62% of tiles are lit", 62, 100).style(SquaresStyle::Share),
            ]),
        )
        .since("1.6"),
        fx(
            "component.stats",
            "BUI 1.6. Two numbers side by side: 48 over \"people opened it\", 14 over \"tiles went up\" with \"6 more than \
             last week\" under it. Clients without 1.6 get one line of text.",
            screen("component.stats", "stats").body(ui![
                stats([
                    stat(48, "people opened it"),
                    stat(14, "tiles went up").change("6 more than last week"),
                ])
                .id("counts"),
            ]),
        )
        .since("1.6"),
        fx(
            "component.day_chart",
            "BUI 1.6. Three columns of squares, 2, none and 5 high, with \"16 March\" and \"Today\" under the ends. \
             Pointing at a day or pressing it shows \"Tue 17 March: 0\". Clients without 1.6 get \"Tiles going up each \
             day: 7\".",
            screen("component.day_chart", "day_chart").body(ui![day_chart(
                "Tiles going up each day",
                [
                    ("Mon 16 March".to_owned(), 2),
                    ("Tue 17 March".to_owned(), 0),
                    ("Wed 18 March".to_owned(), 5),
                ],
                "16 March",
                "Today",
            )]),
        )
        .since("1.6"),
        fx(
            "component.meter",
            "BUI 1.9. A row of columns, highest in the middle, a good half of their full height. Its name \
             for screen readers is \"How loud it is\". Clients without 1.9 get a bar at 60 %.",
            screen("component.meter", "meter").body(ui![meter("How loud it is", 60)]),
        )
        .since("1.9"),
        fx(
            "component.transcript",
            "BUI 1.9. An English line, a Persian line that runs from right to left, and after them, quieter, the \
             words \"and then we\". Each of the two lines has its time of day. Below it an empty transcript that \
             says \"Nothing was said yet.\" Clients without 1.9 get the same words as plain text.",
            screen("component.transcript", "transcript").body(ui![
                transcript(
                    "What was said",
                    [
                        ("2026-12-31T09:05:00Z".to_owned(), "Good morning. Shall we start?".to_owned()),
                        ("2026-12-31T09:05:04Z".to_owned(), "سلام، بله، شروع کنیم.".to_owned()),
                    ],
                )
                .open("and then we"),
                transcript("What was said today", []).empty("Nothing was said yet."),
            ]),
        )
        .since("1.9"),
        fx(
            "component.choice_shows",
            "BUI 1.7. Two choices. \"Which picture\": two square pictures, the first chosen. \"How long\": 7 and 14 days, 7 \
             chosen, and under them seven brighter squares and the button \"Add 7 days\"; choosing 14 days changes both. \
             Clients without 1.7 get a menu, the lengths and a button \"Continue\".",
            screen("component.choice_shows", "choice_shows").body(ui![form(
                "f",
                ui![
                    choice(
                        "picture",
                        "Which picture",
                        vec![
                            option("a", "Pots").image("https://cdn.baldosa.app/i/a/512.webp"),
                            option("b", "Glaze").image("https://cdn.baldosa.app/i/b/512.webp"),
                        ]
                    )
                    .style(ChoiceStyle::Pictures)
                    .value("a"),
                    choice(
                        "days",
                        "How long",
                        [7u32, 14]
                            .map(|d| {
                                option(d.to_string(), format!("{d} days"))
                                    .detail(format!("{d} coins"))
                                    .shows(ui![
                                        squares(format!("{d} more days"), 14, 30).added(d),
                                        button(
                                            format!("Add {d} days"),
                                            Action::submit("rental.renew")
                                        )
                                        .primary(),
                                    ])
                            })
                            .to_vec()
                    )
                    .style(ChoiceStyle::Segmented)
                    .value("7")
                    .required(),
                ]
            )]),
        )
        .since("1.7"),
        fx(
            "component.pictures",
            "BUI 1.7. A card with a warning edge and a large picture beside \"Pots\" and \"Comes down tomorrow\". Under it \
             two square pictures side by side with \"Pots\" and \"Glaze workshop\" under them; each opens something. \
             Clients without 1.7 get a card without an edge, a small picture and a list of rows.",
            screen("component.pictures", "pictures").body(ui![card(ui![row("Pots")
                    .leading(RowLeading::Image {
                        url: "https://cdn.baldosa.app/i/a/512.webp".into(),
                        alt: String::new(),
                        large: true,
                    })
                    .subtitle("Comes down tomorrow")])
                .tone(Tone::Warning), pictures([
                picture(
                    "https://cdn.baldosa.app/i/a/512.webp",
                    "Pots",
                    Action::navigate("/a")
                ),
                picture(
                    "https://cdn.baldosa.app/i/b/512.webp",
                    "Glaze workshop",
                    Action::navigate("/b")
                ),
            ])]),
        )
        .since("1.7"),
        fx(
            "component.section_folded",
            "BUI 1.8. Two questions, closed: \"What are coins?\" and \"Who can see my picture?\", each with a mark that it opens. \
             A tap opens one and shows its text under it; another closes it. Clients without 1.8 show both texts.",
            screen("component.section_folded", "section_folded").body(ui![
                section(
                    "What are coins?",
                    ui![text("One coin lights one tile for one day.")]
                )
                .folded(),
                section("Who can see my picture?", ui![text("Everybody.")]).folded(),
            ]),
        )
        .since("1.8"),
        fx(
            "component.toggle_saves",
            "BUI 1.8. A form with one switch, \"A tile is about to come down\", on, with \"One email, the day before\" in small \
             under it. Switching it submits the form at once. Clients without 1.8 show the switch without the small text.",
            screen("component.toggle_saves", "toggle_saves").body(ui![form(
                "f",
                ui![toggle("ends", "A tile is about to come down", true)
                    .help("One email, the day before")
                    .on_change(Action::submit("inbox.preferences.save"))]
            )]),
        )
        .since("1.8"),
    ]
}

fn islands() -> Vec<Fixture> {
    vec![
        fx(
            "island.tile_preview",
            "A tile preview drawn by the grid renderer: the picture over accent #E8590C, live-updating from the form's \
             image_upload / colour_picker. Without the island: a square image with the same picture.",
            screen("island.tile_preview", "tile_preview").body(ui![native(
                Island::TilePreview(TilePreviewProps {
                    accent_color: colour("#E8590C"),
                    image_url: Some(img(1, 256)),
                    alt: "Ehsan's bakery".into(),
                    live: true,
                }),
                image(img(1, 256), "Ehsan's bakery").placeholder(colour("#E8590C")),
            )
            .id("preview")]),
        ),
        fx(
            "island.image_upload",
            "In a form: the native ordered picture list with two existing images (first marked as the tile), add / \
             reorder / remove controls, up to 10 images, square crop of at least 256 px, files up to 25 MB of JPEG, \
             PNG or WebP. Submitting sends image_ids as an ordered array. Without the island: a warning banner \
             \"Update the app to change the pictures.\" and the current ids are kept by a hidden input.",
            screen("island.image_upload", "image_upload").body(ui![form(
                "listing",
                ui![
                    native(
                        Island::ImageUpload(image_upload_props(vec![
                            "00000000-0000-7000-8000-000000000101".into(),
                            "00000000-0000-7000-8000-000000000102".into(),
                        ])),
                        vstack(ui![
                            fallback_banner("Update the app to change the pictures."),
                            hidden(
                                "image_ids",
                                vec![
                                    "00000000-0000-7000-8000-000000000101".to_owned(),
                                    "00000000-0000-7000-8000-000000000102".to_owned(),
                                ]
                            ),
                        ]),
                    ),
                    button("Save", Action::submit("listing.save")).primary(),
                ]
            )]),
        ),
        fx(
            "island.colour_picker",
            "In a form: a native colour picker labelled \"Accent colour\" showing #E8590C; it writes \"#RRGGBB\" to \
             accent_color. Without the island: a text field accent_color with pattern ^#[0-9A-Fa-f]{6}$.",
            screen("island.colour_picker", "colour_picker").body(ui![form(
                "listing",
                ui![native(
                    Island::ColourPicker(ColourPickerProps {
                        name: "accent_color".into(),
                        label: "Accent colour".into(),
                        value: Some(colour("#E8590C")),
                        required: true,
                    }),
                    text_field("accent_color", "Accent colour (#RRGGBB)")
                        .value("#E8590C")
                        .required()
                        .autocapitalise(Autocapitalise::None)
                        .pattern("^#[0-9A-Fa-f]{6}$", "Use a colour like #1A2B3C."),
                )]
            )]),
        ),
        fx(
            "island.sign_in",
            "The platform's Google sign-in button; after signing in the client navigates to /me (and refetches \
             visible screens). Without the island: a warning banner.",
            screen("island.sign_in", "sign_in").body(ui![
                text("Sign in to rent tiles and manage your listings."),
                native(
                    Island::SignIn(SignInProps {
                        providers: vec![SignInProvider::Google],
                        then: Some(Box::new(Action::navigate("/me"))),
                    }),
                    fallback_banner("Update the app to sign in."),
                ),
            ]),
        ),
        fx(
            "island.grid_locator",
            "A mini-map centred on tile (3, -4); tapping it runs grid_focus to that tile. Without the island: an info \
             banner with a \"Show on the grid\" button doing the same grid_focus.",
            screen("island.grid_locator", "grid_locator").body(ui![native(
                Island::GridLocator(GridLocatorProps { x: 3, y: -4 }),
                banner(Tone::Info, "Tile 3, -4").button(button(
                    "Show on the grid",
                    Action::grid_focus(3, -4, Some(GridZoom::Medium))
                )),
            )]),
        ),
        fx(
            "island.editor",
            "In a form: a rich-text editor labelled \"Text\" showing a heading \"Opening hours\", a paragraph with bold and \
             a card for the block \"Tags\" with the title \"Skills\" and the items Rust and SQL. The toolbar offers \
             headings, bold, link and bulleted lists only. Submitting sends the Markdown as body, the block as a \
             fence. Without the island: a text area with the Markdown.",
            screen("island.editor", "editor").body(ui![form(
                "page",
                ui![
                    editor("body", "Text")
                        .value(
                            "## Opening hours\n\nWe open at **nine**.\n\n\
                             ```tags\n{\"items\":[\"Rust\",\"SQL\"],\"label\":\"Skills\"}\n```",
                        )
                        .placeholder("Write something…")
                        .required()
                        .max_len(20_000)
                        .tools([
                            EditorTool::Heading,
                            EditorTool::Bold,
                            EditorTool::Link,
                            EditorTool::BulletList,
                        ])
                        .block(
                            editor_block("tags", "Tags")
                                .description("A row of short words")
                                .icon(Icon::Tag)
                                .field(
                                    editor_field("label", "Label", EditorFieldKind::Text)
                                        .max_len(120)
                                )
                                .field(
                                    editor_field("items", "Items", EditorFieldKind::List)
                                        .required()
                                        .max_len(40)
                                        .max_items(40)
                                )
                        )
                        .images(EditorImages {
                            endpoint: "/v1/media".into(),
                            max_bytes: 26_214_400,
                            accepted_types: vec!["image/jpeg".into(), "image/png".into()],
                        }),
                    button("Save", Action::submit("page.save")).primary(),
                ]
            )]),
        )
        .since("1.5"),
        fx(
            "island.audio",
            "A button \"24 Dec, 14:05 (12 s)\" that fetches the recording with the access token and plays it. Without the \
             island: the same words as text.",
            screen("island.audio", "audio").body(ui![native(
                Island::Audio(AudioProps {
                    src: "/v1/memos/01a2a936".into(),
                    label: "24 Dec, 14:05 (12 s)".into(),
                }),
                text("24 Dec, 14:05 (12 s)"),
            )]),
        ),
    ]
}

fn actions() -> Vec<Fixture> {
    vec![
        fx(
            "action.navigate",
            "\"Open wallet\" fetches GET /v1/ui/screens/wallet and shows it with its own presentation; \"Edit as \
             sheet\" overrides the presentation to sheet.",
            screen("action.navigate", "navigate").body(ui![
                button("Open wallet", Action::navigate("/wallet")),
                button(
                    "Edit as sheet",
                    Action::navigate_as("/listing/edit?rental=r-1", Presentation::Sheet)
                ),
            ]),
        ),
        fx(
            "action.dismiss",
            "\"Close\" closes the current sheet (or pops the pushed screen).",
            screen("action.dismiss", "dismiss").body(ui![button("Close", Action::dismiss())]),
        ),
        fx(
            "action.submit",
            "Redeem form. The inline \"Redeem\" button POSTs {\"code\": …} to /v1/ui/actions/voucher.redeem; the footer \
             button submits the same form by id with extra {\"source\":\"footer\"} merged in. Both send an \
             Idempotency-Key; while in flight the button is disabled with progress; client-side rules (required, \
             min 4) block submission with inline errors first.",
            screen("action.submit", "submit")
                .body(ui![form(
                    "redeem",
                    ui![
                        text_field("code", "Voucher code")
                            .required()
                            .min_len(4)
                            .autocapitalise(Autocapitalise::Characters),
                        button("Redeem", Action::submit("voucher.redeem")).primary(),
                    ]
                )])
                .footer(ui![button(
                    "Redeem (footer)",
                    Action::submit_form("voucher.redeem", "redeem").param("source", "footer")
                )
                .primary()]),
        ),
        fx(
            "action.call",
            "\"Rent for 30 days\" POSTs {\"x\":3,\"y\":-4,\"days\":30} to /v1/ui/actions/rental.create with an \
             Idempotency-Key, without any form.",
            screen("action.call", "call").body(ui![button(
                "Rent for 30 days",
                Action::call("rental.create")
                    .param("x", 3)
                    .param("y", -4)
                    .param("days", 30)
            )
            .primary()]),
        ),
        fx(
            "action.open_url",
            "Four links out: an untrusted https URL (client shows the destination and asks first), a trusted one \
             (opens directly), a mailto: and a tel: URL (handed to the system).",
            screen("action.open_url", "open_url").body(ui![
                button(
                    "Visit website",
                    Action::open_url("https://example.org/bakery")
                ),
                button(
                    "Help",
                    Action::open_url_trusted("https://baldosa.test/help")
                ),
                button("Email", Action::open_url("mailto:hello@example.org")),
                button("Call", Action::open_url("tel:+34600000000")),
            ]),
        ),
        fx(
            "action.share",
            "\"Share\" opens the native share sheet (Web Share API, or copy-link fallback on web) with the URL and \
             text.",
            screen("action.share", "share").body(ui![button(
                "Share",
                Action::share(
                    "https://baldosa.test/@3,-4",
                    Some("Ehsan's bakery on Baldosa".into())
                )
            )]),
        ),
        fx(
            "action.copy",
            "\"Copy code\" puts WELCOME-2026 on the clipboard and shows the toast \"Code copied\".",
            screen("action.copy", "copy").body(ui![button(
                "Copy code",
                Action::copy("WELCOME-2026", "Code copied")
            )]),
        ),
        fx(
            "action.refresh",
            "The screen depends on keys wallet and me. \"Refresh\" refetches every visible screen whose refresh.keys \
             include wallet or tile:3:-4 (so this one, via wallet); the grid refetches nothing (no chunk keys).",
            screen("action.refresh", "refresh")
                .refresh_on([Key::wallet(), Key::me()])
                .body(ui![button(
                    "Refresh",
                    Action::refresh([Key::wallet(), Key::tile(3, -4)])
                )]),
        ),
        fx(
            "action.grid_focus",
            "Three buttons close all sheets and fly the camera to tile (3, -4): without zoom (keep the current \
             zoom), at overview (colour level) and close (largest picture level).",
            screen("action.grid_focus", "grid_focus").body(ui![
                button("Show tile", Action::grid_focus(3, -4, None)),
                button(
                    "Overview",
                    Action::grid_focus(3, -4, Some(GridZoom::Overview))
                ),
                button("Close up", Action::grid_focus(3, -4, Some(GridZoom::Close))),
            ]),
        ),
        fx(
            "action.sign_in",
            "\"Sign in\" starts the native sign-in flow; on success it navigates to /rent/3/-4. \"Sign in only\" \
             has no follow-up.",
            screen("action.sign_in", "sign_in").body(ui![
                button(
                    "Sign in",
                    Action::sign_in(Some(Action::navigate("/rent/3/-4")))
                )
                .primary(),
                button("Sign in only", Action::sign_in(None)),
            ]),
        ),
        fx(
            "action.sign_out",
            "\"Sign out\" asks for confirmation, then signs out natively and returns to the grid.",
            screen("action.sign_out", "sign_out").body(ui![button("Sign out", Action::sign_out())
                .destructive()
                .icon(Icon::SignOut)
                .confirm(confirm("Sign out?", "Sign out", "Cancel"))]),
        ),
        fx(
            "action.print",
            "BUI 1.3. \"Print\" opens the platform's print dialog for the current screen. The second button carries \
             a fallback: a client without 1.3 copies the address instead.",
            screen("action.print", "print").body(ui![
                button("Print", Action::print()).icon(Icon::Print),
                button(
                    "Print or copy",
                    Action::Print {
                        fallback: Some(Box::new(Action::copy(
                            "https://baldosa.app/c/cv",
                            "Link copied"
                        ))),
                    }
                ),
            ]),
        )
        .since("1.3"),
    ]
}

fn results() -> Vec<Fixture> {
    vec![
        result(
            "result.ok",
            "Shows the positive toast, invalidates tile:3:-4, chunk:0:-1 and wallet (refetch visible screens; the grid \
             fetches chunk 0,-1 at version 43 at once), then replaces the current screen with the listing editor.",
            ActionResult::ok()
                .toast("Tile rented until 28 Dec", Tone::Positive)
                .invalidate([Key::tile(3, -4), Key::chunk(0, -1), Key::wallet()])
                .published_chunk(0, -1, 43)
                .then(Action::navigate_as(
                    "/listing/edit?rental=r-1",
                    Presentation::Replace,
                )),
        ),
        result(
            "result.ok_minimal",
            "Nothing visible happens (no toast, no refetch, no follow-up); a submitting button returns to normal.",
            ActionResult::ok(),
        ),
        result(
            "result.ok_values",
            "Nothing visible happens: the form's hidden input version becomes 8, and everything typed in the form stays \
             (the form does not start again).",
            ActionResult::ok().value("version", 8),
        )
        .since("1.5"),
        result(
            "result.ok_dismiss",
            "Shows a neutral toast \"Saved\", refetches screens depending on me, and closes the current sheet.",
            ActionResult::ok()
                .toast("Saved", Tone::Neutral)
                .invalidate([Key::me()])
                .then(Action::dismiss()),
        ),
        result(
            "result.invalid",
            "Keeps form state; shows \"Title must be 80 characters or fewer.\" under the title input and the danger \
             banner at the top of the form; focus moves to the title field. The link_url error appears under that \
             field.",
            ActionResult::invalid(
                [
                    (
                        "title".to_owned(),
                        "Title must be 80 characters or fewer.".to_owned(),
                    ),
                    (
                        "link_url".to_owned(),
                        "Links must start with https://.".to_owned(),
                    ),
                ],
                "Please fix the highlighted fields.",
            ),
        ),
        result(
            "result.error",
            "Shows the danger banner \"You need 300 coins; you have 120.\" with an \"Open wallet\" button (navigates to \
             /wallet when tapped); form state and the screen stay; screens depending on wallet are refetched.",
            ActionResult::Error {
                code: "insufficient_funds".into(),
                banner: banner(Tone::Danger, "You need 300 coins; you have 120.")
                    .button(button("Open wallet", Action::navigate("/wallet"))),
                invalidate: vec![Key::wallet()],
                then: None,
            },
        ),
        result(
            "result.error_then",
            "Shows the danger banner \"Someone rented this tile a moment ago.\", refetches tile:3:-4 and chunk:0:-1, \
             and closes the sheet.",
            ActionResult::error("tile_taken", "Someone rented this tile a moment ago.")
                .invalidate([Key::tile(3, -4), Key::chunk(0, -1)])
                .then(Action::dismiss()),
        ),
        result(
            "result.replace",
            "Swaps the current screen in place for the returned rent screen (same navigation depth, no animation \
             beyond a cross-fade) and shows the info toast.",
            ActionResult::replace(
                Screen::sheet("rent", "/rent/3/-4")
                    .title("Rent tile 3, -4")
                    .body(ui![form(
                        "rent",
                        ui![choice(
                            "days",
                            "Duration",
                            vec![
                                option("7", "7 days").detail("70 coins"),
                                option("30", "30 days").detail("300 coins")
                            ]
                        )
                        .value("30")
                        .required()]
                    )])
                    .footer(ui![button(
                        "Rent",
                        Action::submit_form("rental.create", "rent")
                            .param("x", 3)
                            .param("y", -4)
                    )
                    .primary()]),
            )
            .toast("Prices updated", Tone::Info),
        ),
    ]
}

fn long_words() -> String {
    "Supercalifragilisticexpialidocious_and_an_unbroken_identifier_0123456789_that_must_wrap_rather_than_overflow"
        .to_owned()
}

fn states() -> Vec<Fixture> {
    let long = "Baldosa is a wrapping, zoomable wall of square tiles that people rent with internal coins. ".repeat(12);
    vec![
        fx(
            "state.task_rows",
            "BUI 1.1. A list of tasks: each row starts with a checkbox (ticking runs todos.task.complete or \
             todos.task.reopen with the task id); the first box is in the danger tone (priority 1), the second \
             ticked. Labels \"home\" and \"errand\" show as badges under the first title; the sub-task row is \
             indented one level. A 1.0 client shows a check icon on the ticked row and no box on the others.",
            screen("state.task_rows", "Inbox").body(ui![list(vec![
                row("Buy milk")
                    .check(false, Action::call("todos.task.complete").param("id", "1"))
                    .check_tone(Tone::Danger)
                    .badge(badge("home", Tone::Info))
                    .badge(badge("errand", Tone::Neutral))
                    .action(Action::navigate("/todos/tasks/1")),
                row("Call the bank")
                    .check(true, Action::call("todos.task.reopen").param("id", "2"))
                    .action(Action::navigate("/todos/tasks/2")),
                row("Sub-task")
                    .check(false, Action::call("todos.task.complete").param("id", "3"))
                    .indent(1),
            ])]),
        )
        .since("1.1"),
        fx(
            "state.empty",
            "A screen with no rows: the list shows its empty_state (history icon, \"No history\"), and a section \
             with no children renders only its title.",
            screen("state.empty", "Empty").body(ui![
                list(vec![]).id("history").empty(
                    empty_state("No history").icon(Icon::History).message("Coins you earn and spend appear here.")
                ),
                section("Nothing here", ui![]),
            ]),
        ),
        fx(
            "state.empty_body",
            "A titled screen with no toolbar, body or footer: the client shows only the title bar.",
            screen("state.empty_body", "Nothing"),
        ),
        fx(
            "state.error",
            "An error screen: danger banner with title \"Something went wrong\" and a \"Try again\" button that \
             refreshes the key wallet.",
            screen("state.error", "Wallet").refresh_on([Key::wallet()]).body(ui![banner(
                Tone::Danger,
                "We could not load your wallet."
            )
            .title("Something went wrong")
            .button(button("Try again", Action::refresh([Key::wallet()])))]),
        ),
        fx(
            "state.loading",
            "A paginated list of two rows with next=/wallet?cursor=c2: as the end scrolls into view the client shows 3 \
             skeleton rows while it fetches the next page and appends the rows of the list with id \"history\" from \
             the response.",
            screen("state.loading", "History").body(ui![list(vec![
                row("Voucher redeemed").trailing_value(DisplayValue::coins(300)),
                row("Rented tile 3, -4").trailing_value(DisplayValue::coins(-300)),
            ])
            .id("history")
            .next("/wallet?cursor=c2", 3)]),
        ),
        fx(
            "state.disabled",
            "Disabled controls are visible but inert and announced as disabled: a text field, text area, choice, \
             toggle, stepper, a primary button and an icon button.",
            screen("state.disabled", "Disabled")
                .toolbar(ui![icon_button(Icon::Edit, "Edit", Action::dismiss()).disabled()])
                .body(ui![form(
                    "f",
                    ui![
                        text_field("title", "Title").value("Locked").disabled(),
                        text_area("description", "Description").value("Locked").disabled(),
                        choice("days", "Duration", vec![option("7", "7 days")]).value("7").disabled(),
                        toggle("visible", "Visible", true).disabled(),
                        stepper("days_n", "Days", 1, 365, 30).disabled(),
                        button("Save", Action::submit("listing.save")).primary().disabled(),
                    ]
                )]),
        ),
        Fixture {
            name: "state.long_text",
            kind: FixtureKind::Screen,
            conforms: true,
            description: "Long content wraps and never truncates or overflows horizontally: a long title, a ~1,000 \
                          character paragraph, an unbroken 110-character word, long row titles/subtitles and a long \
                          button label (wraps or grows), long key_value labels and values.",
            document: doc(
                &screen("state.long_text", &format!("A very long screen title that must wrap or truncate natively in the navigation bar {}", "…"))
                    .body(ui![
                        title("A headline long enough to wrap onto at least two lines on a phone in portrait"),
                        text(long.trim_end()),
                        text(long_words()).style(TextStyle::Mono),
                        list(vec![row("A row title that is long enough to wrap onto a second line on narrow screens")
                            .subtitle("And a subtitle that is even longer so it wraps as well, without pushing the trailing value off screen")
                            .trailing_value(DisplayValue::coins(1_000_000_000))]),
                        key_value([(
                            "A long label that wraps".to_owned(),
                            DisplayValue::text("A long value that also wraps instead of being cut off at the edge"),
                        )]),
                        badge("A rather long badge label", Tone::Info),
                    ])
                    .footer(ui![button("A primary button with a label long enough to need two lines", Action::dismiss()).primary()]),
            ),
            since: crate::BUI_BASELINE,
        },
        fx(
            "state.nested_layout",
            "Deep nesting renders without clipping: section > card > vstack > hstack (avatar + vstack of texts + \
             spacer + badge) > …, then a card inside a card with a nested key_value and button.",
            screen("state.nested_layout", "Nested").body(ui![section(
                "Owner",
                ui![card(ui![vstack(ui![
                    hstack(ui![
                        avatar("Ana Pérez"),
                        vstack(ui![headline("Ana Pérez"), caption("Member since 2026")]).spacing(Spacing::Xs),
                        spacer(),
                        badge("Owner", Tone::Info),
                    ])
                    .align(Align::Centre),
                    divider(),
                    card(ui![
                        key_value([("Tiles".to_owned(), DisplayValue::number(3))]),
                        hstack(ui![spacer(), button("Profile", Action::navigate("/me")).plain()]),
                    ]),
                ])
                .spacing(Spacing::S)])]
            )]),
        ),
    ]
}

fn screens() -> Vec<Fixture> {
    vec![
        fx(
            "screen.envelope",
            "Every envelope field: a sheet (medium and large detents; side panel ≥ 900 px on web) titled \"Ehsan's \
             bakery\", refetched on appear and when tile:3:-4 is invalidated, a share icon button in the toolbar, a \
             body and a sticky footer with a primary button.",
            Screen::sheet("tile", "/tile/3/-4")
                .title("Ehsan's bakery")
                .refresh_on_appear()
                .refresh_on([Key::tile(3, -4)])
                .toolbar(ui![icon_button(
                    Icon::Share,
                    "Share",
                    Action::share("https://baldosa.test/@3,-4", None)
                )])
                .body(ui![text("Fresh bread daily.")])
                .footer(ui![button(
                    "Rent for 30 days",
                    Action::navigate("/rent/3/-4")
                )
                .primary()]),
        ),
        fx(
            "screen.presentation_full_screen",
            "Presented full screen (cover on iOS, full-viewport panel on web) with a close button.",
            Screen::full_screen("onboarding", "/onboarding")
                .title("Welcome")
                .toolbar(ui![icon_button(Icon::Close, "Close", Action::dismiss())])
                .body(ui![
                    title("Welcome to Baldosa"),
                    text("Rent a tile, make it yours.")
                ]),
        ),
        fx(
            "screen.document",
            "BUI 1.3. A document printed on A4 that looks like the sheet on screen (white, 210 mm wide, black text, \
             whatever the theme). A Print button in the toolbar. Printing shows only the body: no navigation, title \
             bar, toolbar or footer; light colours; 14 mm × 16 mm margins; the file name offered for a PDF is \
             \"Ana Pérez – CV\". Clients without 1.3 get neither the document nor the Print button.",
            Screen::push("cms_page", "/cv")
                .title("CV")
                .document(crate::Document {
                    paper: crate::Paper::A4,
                    look: crate::DocumentLook::Paper,
                    file_name: Some("Ana Pérez – CV".into()),
                })
                .toolbar(ui![icon_button(Icon::Print, "Print", Action::print())])
                .body(ui![
                    title("Ana Pérez"),
                    text("Engineer · Lisbon").tone(TextTone::Secondary),
                    divider(),
                    hstack(ui![
                        vstack(ui![
                            text("Staff engineer, Acme").style(TextStyle::Headline),
                            text("Lisbon").style(TextStyle::Caption).tone(TextTone::Secondary),
                        ])
                        .spacing(Spacing::None),
                        spacer(),
                        text("2021 – now").style(TextStyle::Caption).tone(TextTone::Secondary),
                    ]),
                ]),
        )
        .since("1.3"),
        fx(
            "screen.update_required",
            "Root screen shown when the client is below the minimum version: centred empty state with a refresh \
             icon, message and a primary \"Update\" button opening the store URL directly (trusted).",
            Screen::update_required(
                "Update required",
                "This version of Baldosa is too old. Update to keep using it.",
                "Update",
                "https://baldosa.test/download",
            ),
        ),
        fx(
            "screen.public_tile",
            "A pre-built public tile sheet as published to the bucket (baseline: core components and actions only): \
             picture, title, description, link, contact, owner and share button. The API's viewer-specific screen \
             (/tile/3/-4/actions) adds toolbar and footer items.",
            Screen::sheet("tile", "/tile/3/-4")
                .title("Ehsan's bakery")
                .refresh_on([Key::tile(3, -4)])
                .toolbar(ui![icon_button(
                    Icon::Share,
                    "Share",
                    Action::share("https://baldosa.test/@3,-4", Some("Ehsan's bakery".into()))
                )])
                .body(ui![
                    image(img(1, 1024), "Ehsan's bakery").placeholder(colour("#E8590C")),
                    title("Ehsan's bakery"),
                    text("Fresh bread daily. Open 8:00–14:00, closed on Sundays."),
                    group(ui![
                        row("Website")
                            .icon(Icon::Link)
                            .subtitle("example.org")
                            .action(Action::open_url("https://example.org/bakery")),
                        row("Contact")
                            .icon(Icon::Mail)
                            .subtitle("hello@example.org"),
                        row("Ana Pérez")
                            .leading(RowLeading::Avatar {
                                name: "Ana Pérez".into(),
                                url: None
                            })
                            .subtitle("Owner"),
                    ]),
                ]),
        ),
    ]
}

fn compat_fixtures() -> Vec<Fixture> {
    let s = |body: Value| {
        json!({
            "bui": "1.1", "id": "compat", "route": "/dev/gallery/compat", "presentation": "push",
            "title": "Compatibility", "body": body
        })
    };
    vec![
        compat(
            "compat.unknown_component_with_fallback",
            FixtureKind::Screen,
            "A component type this client does not know (\"carousel\") renders its fallback: the text \"Photos: 3\". \
             Text before and after renders normally.",
            s(json!([
                { "type": "text", "text": "Before" },
                { "type": "carousel", "items": [1, 2, 3], "fallback": { "type": "text", "text": "Photos: 3" } },
                { "type": "text", "text": "After" }
            ])),
        ),
        compat(
            "compat.unknown_component",
            FixtureKind::Screen,
            "An unknown component type without a fallback renders a small native \"Update the app to see this.\" \
             placeholder; no crash, the rest of the screen renders.",
            s(json!([
                { "type": "text", "text": "Before" },
                { "type": "hologram", "intensity": 3 },
                { "type": "text", "text": "After" }
            ])),
        ),
        compat(
            "compat.unknown_action_with_fallback",
            FixtureKind::Screen,
            "Tapping the button whose action type is unknown (\"vibrate\") runs the action's fallback: navigate to \
             /wallet.",
            s(json!([
                { "type": "button", "label": "Buzz", "action": {
                    "type": "vibrate", "pattern": [1, 2], "fallback": { "type": "navigate", "route": "/wallet" } } }
            ])),
        ),
        compat(
            "compat.unknown_action",
            FixtureKind::Screen,
            "Tapping the button whose action type is unknown and has no fallback shows the native \"Update the app to \
             use this.\" message; nothing else happens.",
            s(json!([
                { "type": "button", "label": "Teleport", "action": { "type": "teleport", "x": 1 } }
            ])),
        ),
        compat(
            "compat.unknown_island",
            FixtureKind::Screen,
            "A native island this client does not know (\"purchase\") renders its fallback banner \"Update the app \
             to buy coins.\"",
            s(json!([
                { "type": "native", "island": "purchase", "props": { "package": "p1" },
                  "fallback": { "type": "banner", "tone": "warning", "text": "Update the app to buy coins." } }
            ])),
        ),
        compat(
            "compat.unknown_props_and_values",
            FixtureKind::Screen,
            "Unknown props are ignored and unknown enum values fall back to the prop's default: the text renders in \
             body style, default tone (\"style\":\"display\", \"tone\":\"neon\" unknown); the button renders secondary \
             (\"style\":\"glow\" unknown) and works; the stack uses spacing m. The icon_button with an unknown icon \
             shows its label as text.",
            s(json!([
                { "type": "vstack", "spacing": "xxl", "align": "baseline", "children": [
                    { "type": "text", "text": "Unknown style and tone", "style": "display", "tone": "neon", "marquee": true },
                    { "type": "button", "label": "Still works", "style": "glow", "action": { "type": "dismiss" }, "haptic": "light" },
                    { "type": "icon_button", "icon": "rocket", "label": "Launch", "action": { "type": "dismiss" } }
                ]}
            ])),
        ),
        compat(
            "compat.unknown_status",
            FixtureKind::ActionResult,
            "An ActionResult with an unknown status is treated as an error: the banner is shown, nothing else \
             (no toast, no invalidation, no follow-up) runs.",
            json!({
                "status": "queued", "eta_secs": 5,
                "banner": { "tone": "info", "text": "Your request is queued." },
                "toast": { "text": "ignored" }, "invalidate": ["wallet"]
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::BuiDocument;

    #[test]
    fn names_are_unique_and_file_safe() {
        let mut seen = BTreeSet::new();
        for f in all() {
            assert!(seen.insert(f.name), "duplicate {}", f.name);
            assert!(
                f.name.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'.'
                    || b == b'_'),
                "{}",
                f.name
            );
        }
    }

    #[test]
    fn conforming_fixtures_round_trip_and_validate() {
        for f in all().into_iter().filter(|f| f.conforms) {
            let decoded: BuiDocument = serde_json::from_value(f.document.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", f.name));
            assert_eq!(
                serde_json::to_value(&decoded).unwrap(),
                f.document,
                "{}",
                f.name
            );
            let kind_matches = matches!(
                (&decoded, f.kind),
                (BuiDocument::Screen(_), FixtureKind::Screen)
                    | (BuiDocument::ActionResult(_), FixtureKind::ActionResult)
                    | (BuiDocument::Theme(_), FixtureKind::Theme)
            );
            assert!(kind_matches, "{} decoded as the wrong kind", f.name);
            match decoded {
                BuiDocument::Screen(s) => s
                    .validate(&policy())
                    .unwrap_or_else(|e| panic!("{}: {e}", f.name)),
                BuiDocument::ActionResult(r) => r
                    .validate(&policy())
                    .unwrap_or_else(|e| panic!("{}: {e}", f.name)),
                BuiDocument::Theme(_) => {}
            }
        }
    }

    #[test]
    fn compat_fixtures_do_not_decode_as_1_0() {
        for f in all().into_iter().filter(|f| !f.conforms) {
            assert!(f.name.starts_with("compat."), "{}", f.name);
            let decoded = serde_json::from_value::<BuiDocument>(f.document.clone());
            // `unknown_props_and_values` fails on the enum values; the rest on the unknown types/status.
            assert!(decoded.is_err(), "{} unexpectedly decodes", f.name);
        }
    }

    #[test]
    fn public_tile_is_baseline_only() {
        let f = all()
            .into_iter()
            .find(|f| f.name == "screen.public_tile")
            .unwrap();
        let s: crate::Screen = serde_json::from_value(f.document).unwrap();
        assert!(s.walk().iter().all(|c| c.is_core()));
    }
}
