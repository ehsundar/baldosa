//! Rendering (messaging/docs/messaging.md §3.1): a template, a copy revision and checked parameters become
//! what each channel shows. Pure: no database, no network, so every template is rendered in tests with
//! its sample and seeded copy, and again for the admin's preview.
//!
//! - Placeholders are filled first. In a line (subject, title…) a value is plain text; in Markdown it is
//!   escaped so it can never become markup (`[click](https://evil)` stays those characters), and a `url`
//!   parameter is only ever a link's target.
//! - The inbox gets BUI components (`bui_server::markdown`, as the CMS's pages).
//! - Email gets one HTML layout (`email.html`: light and dark, inline styles) and a plain-text part.
//! - A device gets a short plain-text notification ([`device`]).

pub mod device;
pub mod email;

use std::collections::BTreeMap;

use bui::Component;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    copy::{CopyFields, fill},
    templates::{Category, Channel, ParamValue, Template, Values, params::display},
};

/// The platform's address, for links and the email's footer.
#[derive(Debug, Clone, Copy)]
pub struct Site<'a> {
    /// `https://baldosa.app`.
    pub origin: &'a str,
    /// `baldosa.app`: links there are our own.
    pub host: &'a str,
    /// Where the footer's Help link goes (`[contact] help_path`).
    pub help: &'a str,
}

/// What the inbox keeps.
#[derive(Debug, Clone, PartialEq)]
pub struct Inbox {
    pub title: String,
    pub body: Vec<Component>,
    /// The item's button target (the template's `link`).
    pub link: Option<String>,
}

/// An email, ready for a connector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Email {
    pub subject: String,
    pub preheader: String,
    pub html: String,
    pub text: String,
    /// Extra headers (`List-Unsubscribe`, `List-Unsubscribe-Post`), added for the recipient at plan
    /// time ([`email::with_unsubscribe`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

/// Everything a message becomes.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub inbox: Inbox,
    /// When the template uses email.
    pub email: Option<Email>,
    /// When the template notifies devices; the error says why these values make no notification.
    pub device: Option<Result<device::Notification, String>>,
}

/// Why the person gets this email: the footer's sentence per category. A code fallback until a CMS
/// fragment holds it (messaging/docs/messaging.md §3.1).
pub fn footer_sentence(category: Category) -> &'static str {
    match category {
        Category::Transactional => "You get this because of something you did on baldosa.app.",
        Category::Service => "You get this because you have an account on baldosa.app.",
        Category::Invitation => {
            "You get this because someone invited you to baldosa.app. You won\u{2019}t get more than a few."
        }
        Category::Marketing => "You get this because you asked for news from baldosa.app.",
    }
}

/// Backslash-escapes every ASCII punctuation character, so the text stays text in Markdown.
pub fn escape_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// [`escape_markdown`] for text of several lines: each break is a hard one, and an empty line does not end
/// the paragraph, so a quote around it holds all of it.
fn escape_lines(s: &str) -> String {
    let lines: Vec<String> = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(escape_markdown)
        .collect();
    lines.join("\\\n")
}

/// One line: control characters (line breaks included) become spaces, so a subject cannot carry a
/// header.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Fills a line field.
fn line(text: &str, values: &Values, names: &BTreeMap<Uuid, String>) -> String {
    one_line(&fill(text, |name, _| match values.get(name) {
        // A url is never visible text (copy-check refuses it here).
        Some(ParamValue::Url(_)) | None => String::new(),
        Some(v) => display(v, names),
    }))
}

/// Fills a Markdown field.
fn markdown(text: &str, values: &Values, names: &BTreeMap<Uuid, String>) -> String {
    fill(text, |name, link_target| match values.get(name) {
        Some(ParamValue::Url(u)) if link_target => u.clone(),
        Some(ParamValue::Url(_)) | None => String::new(),
        Some(v) if !link_target => escape_lines(&display(v, names)),
        Some(_) => String::new(),
    })
}

/// Renders `template` with `copy` and `values`. `names` are the display names of `user` values.
pub fn render(
    template: &Template,
    copy: &CopyFields,
    values: &Values,
    names: &BTreeMap<Uuid, String>,
    site: Site<'_>,
) -> Rendered {
    let link = template.link.as_ref().and_then(|l| match values.get(l) {
        Some(ParamValue::Url(u)) => Some(u.clone()),
        _ => None,
    });
    let inbox = Inbox {
        title: line(&copy.inbox_title, values, names),
        body: bui_server::markdown::to_components(
            &markdown(&copy.inbox_body, values, names),
            site.host,
        ),
        link: link.clone(),
    };
    let email = template.external.contains(&Channel::Email).then(|| {
        let subject = line(&copy.email_subject, values, names);
        let preheader = line(&copy.email_preheader, values, names);
        let body = markdown(&copy.email_body, values, names);
        let button = line(&copy.email_button, values, names);
        let button = link
            .as_deref()
            .filter(|_| !button.is_empty())
            .map(|href| (button.as_str(), href));
        let footer = template
            .why
            .as_deref()
            .unwrap_or_else(|| footer_sentence(template.category));
        Email {
            html: email::html(&subject, &preheader, &body, button, footer, site),
            text: email::text(&body, button, footer, site),
            subject,
            preheader,
            headers: BTreeMap::new(),
        }
    });
    let device = template
        .device
        .as_ref()
        .map(|target| device::notification(target, copy, values, names));
    Rendered {
        inbox,
        email,
        device,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        copy::{SEEDS, parse_seed},
        templates::Templates,
    };
    use serde_json::{Value, json};

    const SITE: Site<'static> = Site {
        origin: "https://baldosa.app",
        host: "baldosa.app",
        help: "https://baldosa.app/tiles/pages/help",
    };

    fn templates() -> Templates {
        Templates::load(&Config::defaults().unwrap().limits.messaging).unwrap()
    }

    #[test]
    fn every_template_renders_its_sample_with_its_seeded_copy() {
        let ts = templates();
        let policy = bui::Policy {
            max_document_bytes: 200_000,
            ..Default::default()
        };
        for t in ts.all() {
            let (_, seed) = SEEDS.iter().find(|(id, _)| *id == t.id).unwrap();
            let copy = parse_seed(seed).unwrap();
            let values = t.check_params(&t.sample, SITE.host).unwrap();
            let names: BTreeMap<Uuid, String> = crate::templates::params::users(&values)
                .into_iter()
                .map(|id| (id, "Ana López".to_owned()))
                .collect();
            let r = render(t, &copy, &values, &names, SITE);
            assert!(!r.inbox.title.is_empty(), "{}", t.id);
            bui::Screen::push("t", "/t")
                .body(r.inbox.body.clone())
                .validate(&policy)
                .unwrap();
            if t.external.contains(&Channel::Email) {
                let e = r.email.unwrap();
                assert!(!e.subject.is_empty() && !e.text.is_empty());
                assert!(e.html.contains("<!DOCTYPE html>"));
                assert!(!e.html.contains("{{"), "{}: a placeholder was left", t.id);
            }
            assert_eq!(r.device.is_some(), t.external.contains(&Channel::Device));
            if let Some(d) = r.device {
                assert!(!d.unwrap().text.contains("{{"), "{}", t.id);
            }
        }
    }

    #[test]
    fn the_invitation_reads_well() {
        let ts = templates();
        let t = ts.get("platform.invitation").unwrap();
        let copy = parse_seed(crate::copy::seed("platform.invitation")).unwrap();
        let values = t.check_params(&t.sample, SITE.host).unwrap();
        let id: Uuid = t.sample["inviter"].as_str().unwrap().parse().unwrap();
        let names = BTreeMap::from([(id, "Ana".to_owned())]);
        let r = render(t, &copy, &values, &names, SITE);
        let e = r.email.unwrap();
        assert_eq!(e.subject, "Ana invited you to baldosa.app");
        assert!(
            e.html.contains("href=\"https://baldosa.app/\""),
            "{}",
            e.html
        );
        assert!(e.html.contains("Accept the invitation"));
        assert!(
            e.text
                .contains("Accept the invitation: https://baldosa.app/"),
            "{}",
            e.text
        );
        assert!(e.text.contains("Ana invited you"), "{}", e.text);
        assert_eq!(r.inbox.link.as_deref(), Some("https://baldosa.app/"));
    }

    #[test]
    fn the_rental_reminder_and_the_receipt_read_well() {
        let ts = templates();
        let rendered = |id: &str| {
            let t = ts.get(id).unwrap();
            let copy = parse_seed(crate::copy::seed(id)).unwrap();
            let values = t.check_params(&t.sample, SITE.host).unwrap();
            render(t, &copy, &values, &BTreeMap::new(), SITE)
        };
        let r = rendered("tiles.rental-expiring");
        let e = r.email.unwrap();
        assert_eq!(
            e.subject,
            "Your tile at -12, 40 is paid until Tue 22 Dec, 18:00 UTC"
        );
        assert!(e.text.contains("3 more days"), "{}", e.text);
        assert!(
            e.text
                .contains("Open the tile: https://baldosa.app/tiles/@-12,40"),
            "{}",
            e.text
        );
        assert_eq!(
            r.inbox.link.as_deref(),
            Some("https://baldosa.app/tiles/@-12,40")
        );

        let r = rendered("store.receipt");
        let e = r.email.unwrap();
        assert_eq!(e.subject, "Your receipt: 3 tile passes, 30 days each");
        assert!(e.text.contains("£4.50, paid"), "{}", e.text);
        assert!(e.text.contains("Order 0193a2b4"), "{}", e.text);
        assert_eq!(r.inbox.title, "Receipt: 3 tile passes, 30 days each");
    }

    #[test]
    fn device_notifications_are_plain_and_short() {
        let ts = templates();
        let t = ts.get("mosaic.notice").unwrap();
        let mut copy = parse_seed(crate::copy::seed("mosaic.notice")).unwrap();
        copy.push_title = "Hello: {{headline}}".into();
        let with = |headline: &str, app: &str, route: Option<&str>| {
            let mut given = json!({ "headline": headline, "message": "**a** <b>", "app": app });
            if let Some(r) = route {
                given["route"] = json!(r);
            }
            let values = t
                .check_params(given.as_object().unwrap(), SITE.host)
                .unwrap();
            render(t, &copy, &values, &BTreeMap::new(), SITE)
                .device
                .unwrap()
        };
        let n = with("Hi", "timer", Some("/start/10")).unwrap();
        assert_eq!(
            serde_json::to_value(&n).unwrap(),
            json!({ "app": "timer", "route": "/start/10", "title": "Hello: Hi",
                    "text": "**a** <b>", "sound": "notice" })
        );
        assert_eq!(with("Hi", "home", None).unwrap().route, "/");
        let long = with(&"é".repeat(60), "timer", None).unwrap().title;
        assert_eq!(long.chars().count(), 60);
        assert!(long.ends_with("é…"), "{long}");
        assert!(with("Hi", "Timer!", None).unwrap_err().contains("app id"));
        assert!(
            with("Hi", "timer", Some("start"))
                .unwrap_err()
                .contains("start with /")
        );
        let route = format!("/{}", "é".repeat(100));
        assert!(
            with("Hi", "timer", Some(&route))
                .unwrap_err()
                .contains("127 bytes")
        );
        copy.push_title = "{{route}}".into();
        let values = t
            .check_params(
                json!({ "headline": "h", "message": "m", "app": "timer" })
                    .as_object()
                    .unwrap(),
                SITE.host,
            )
            .unwrap();
        let r = render(t, &copy, &values, &BTreeMap::new(), SITE);
        assert!(r.device.unwrap().unwrap_err().contains("no title"));
    }

    fn hostile_template() -> Template {
        let text = r#"
id = "baldosa.test"
name = "Test"
category = "service"
channels = ["inbox", "email"]
link = "{{u}}"
[[params]]
name = "t"
type = "text"
[[params]]
name = "u"
type = "url"
[sample]
t = "x"
u = "https://baldosa.app/"
"#;
        Templates::from_files(
            &[("baldosa.test.toml", text)],
            &Config::defaults().unwrap().limits.messaging,
        )
        .unwrap()
        .get("baldosa.test")
        .cloned()
        .unwrap()
    }

    #[test]
    fn values_never_become_markup_or_headers() {
        let t = hostile_template();
        let copy = CopyFields {
            email_subject: "Hi {{t}}".into(),
            email_body: "Dear {{t}}, [open]({{u}}).".into(),
            email_button: "Open".into(),
            inbox_title: "{{t}}".into(),
            inbox_body: "Dear {{t}}".into(),
            ..CopyFields::default()
        };
        let given: serde_json::Map<String, Value> = json!({
            "t": "[click](https://evil.test) <script>alert(1)</script> **bold**",
            "u": "https://baldosa.app/x?a=1&b=2"
        })
        .as_object()
        .unwrap()
        .clone();
        let values = t.check_params(&given, SITE.host).unwrap();
        let r = render(&t, &copy, &values, &BTreeMap::new(), SITE);
        let e = r.email.unwrap();
        assert!(!e.html.contains("evil.test\""), "{}", e.html);
        assert!(!e.html.contains("<script>"));
        assert!(e.html.contains("&lt;script&gt;"));
        assert!(!e.html.contains("<strong>bold"));
        assert!(
            e.html
                .contains("href=\"https://baldosa.app/x?a=1&amp;b=2\""),
            "{}",
            e.html
        );
        assert!(e.text.contains("[click](https://evil.test)"), "{}", e.text);
        // The inbox shows the characters, with no link to evil.test.
        let json = serde_json::to_string(&r.inbox.body).unwrap();
        assert!(json.contains("[click](https://evil.test)"), "{json}");
        assert!(!json.contains("\"url\":\"https://evil.test"));
        // A line break in a value never reaches a subject.
        let mut v = values.clone();
        v.insert("t".into(), ParamValue::Text("a\r\nBcc: x@evil.test".into()));
        let r = render(&t, &copy, &v, &BTreeMap::new(), SITE);
        assert!(!r.email.unwrap().subject.contains('\n'));
    }

    #[test]
    fn a_missing_optional_value_renders_as_nothing() {
        let t = hostile_template();
        let copy = CopyFields {
            inbox_title: "A{{t}}B".into(),
            ..CopyFields::default()
        };
        let r = render(&t, &copy, &Values::new(), &BTreeMap::new(), SITE);
        assert_eq!(r.inbox.title, "AB");
        assert_eq!(r.inbox.link, None);
    }
}
