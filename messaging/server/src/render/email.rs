//! An email's HTML (one layout, `email.html`, inline styles, one look) and its plain-text part,
//! from the filled Markdown body. The Markdown rules are the CMS's: no raw HTML, links `https` (or
//! `mailto:`) only, pictures `https` only; anything else stays text.

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd};

use super::Site;

/// The sender's address receives nothing, so no email may ask for a reply.
const NO_REPLIES: &str = "This address can\u{2019}t receive email. To reach us, use";

const LAYOUT: &str = include_str!("email.html");

/// Escapes text for HTML content and attribute values (braces too, so a value never reads as one of
/// the layout's `{{…}}`).
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '{' => out.push_str("&#123;"),
            '}' => out.push_str("&#125;"),
            c => out.push(c),
        }
    }
    out
}

/// Where the footer's unsubscribe link goes ([`with_unsubscribe`]); an HTML comment, so an email without
/// one shows nothing.
const UNSUBSCRIBE_MARK: &str = "<!--unsubscribe-->";

/// Adds the recipient's unsubscribe link (`url`, from [`crate::unsubscribe`]) to a rendered email: the
/// footer's link, a line of the text part, and the RFC 8058 one-click headers.
pub fn with_unsubscribe(email: &mut super::Email, url: &str) {
    let link = format!(
        " · <a href=\"{}\" style=\"color:#5b6259;\">Unsubscribe</a>",
        escape_html(url)
    );
    email.html = email.html.replacen(UNSUBSCRIBE_MARK, &link, 1);
    email.text = format!("{}Unsubscribe: {url}\n", email.text);
    email
        .headers
        .insert("List-Unsubscribe".into(), format!("<{url}>"));
    email.headers.insert(
        "List-Unsubscribe-Post".into(),
        "List-Unsubscribe=One-Click".into(),
    );
}

/// Whether an email may link to `url`.
fn link_allowed(url: &str) -> bool {
    let https = url
        .strip_prefix("https://")
        .is_some_and(|r| !r.is_empty() && !r.starts_with('/'));
    let mail = url.strip_prefix("mailto:").is_some_and(|a| a.contains('@'));
    (https || mail) && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The Markdown's events with raw HTML dropped and disallowed links and pictures turned into their
/// text.
fn safe_events(markdown: &str) -> Vec<Event<'_>> {
    let mut out = Vec::new();
    let mut links: Vec<bool> = Vec::new();
    let mut image: Option<(CowStr<'_>, String)> = None;
    for e in Parser::new_ext(markdown, Options::empty()) {
        if let Some((_, alt)) = &mut image {
            match e {
                Event::End(TagEnd::Image) => {
                    if let Some((url, alt)) = image.take() {
                        if url.starts_with("https://") && link_allowed(&url) {
                            out.push(Event::Start(Tag::Image {
                                link_type: pulldown_cmark::LinkType::Inline,
                                dest_url: url,
                                title: CowStr::Borrowed(""),
                                id: CowStr::Borrowed(""),
                            }));
                            out.push(Event::Text(alt.into()));
                            out.push(Event::End(TagEnd::Image));
                        } else if !url.is_empty() {
                            out.push(Event::Text(alt.into()));
                        }
                    }
                }
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                _ => {}
            }
            continue;
        }
        match e {
            Event::Html(_) | Event::InlineHtml(_) => {}
            Event::Start(Tag::Link { dest_url, .. }) => {
                let ok = link_allowed(&dest_url);
                links.push(ok);
                if ok {
                    out.push(Event::Start(Tag::Link {
                        link_type: pulldown_cmark::LinkType::Inline,
                        dest_url,
                        title: CowStr::Borrowed(""),
                        id: CowStr::Borrowed(""),
                    }));
                }
            }
            Event::End(TagEnd::Link) => {
                if links.pop().unwrap_or(false) {
                    out.push(Event::End(TagEnd::Link));
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => image = Some((dest_url, String::new())),
            e => out.push(e),
        }
    }
    out
}

/// Inline styles on the tags pulldown-cmark writes (text is escaped, so these strings are only ever
/// tags).
fn styled(html: &str) -> String {
    const SERIF: &str = "font-family:'Cormorant Garamond',Georgia,'Times New Roman',serif;font-weight:600;color:#0b1310;";
    let styles: [(&str, String); 14] = [
        ("<p>", "<p style=\"margin:0 0 16px 0;\">".into()),
        ("<h1>", format!("<h1 style=\"{SERIF}font-size:38px;line-height:1.05;letter-spacing:-0.01em;margin:0 0 20px 0;\">")),
        ("<h2>", format!("<h2 style=\"{SERIF}font-size:26px;line-height:1.15;margin:24px 0 12px 0;\">")),
        ("<h3>", format!("<h3 style=\"{SERIF}font-size:22px;line-height:1.2;margin:20px 0 8px 0;\">")),
        ("<h4>", "<h4 style=\"font-size:16px;margin:16px 0 8px 0;\">".into()),
        ("<ul>", "<ul style=\"margin:0 0 16px 0;padding-left:22px;\">".into()),
        ("<ol>", "<ol style=\"margin:0 0 16px 0;padding-left:22px;\">".into()),
        ("<li>", "<li style=\"margin:0 0 6px 0;\">".into()),
        ("<blockquote>", "<blockquote style=\"margin:0 0 16px 0;padding:18px 20px 2px 20px;border-radius:14px;background:#ece4d0;\">".into()),
        ("<pre>", "<pre style=\"margin:0 0 16px 0;padding:12px;background:#ece4d0;border-radius:14px;overflow:auto;font-size:14px;\">".into()),
        ("<code>", "<code style=\"font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:14px;\">".into()),
        ("<hr />", "<hr style=\"border:0;border-top:1px solid #ddd4bc;margin:20px 0;\" />".into()),
        ("<a href=", "<a style=\"color:#0b1310;\" href=".into()),
        ("<img src=", "<img style=\"width:220px;max-width:100%;height:auto;border-radius:20px;\" src=".into()),
    ];
    let mut out = html.to_owned();
    for (tag, with) in &styles {
        out = out.replace(tag, with);
    }
    out
}

/// The body's HTML (no layout).
pub fn body_html(markdown: &str) -> String {
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, safe_events(markdown).into_iter());
    styled(&html)
}

/// The whole email's HTML. `button` is `(label, href)`; the href is a checked `url` parameter.
pub fn html(
    subject: &str,
    preheader: &str,
    markdown: &str,
    button: Option<(&str, &str)>,
    footer: &str,
    site: Site<'_>,
) -> String {
    let button = button.map_or_else(String::new, |(label, href)| {
        format!(
            "<table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\" style=\"margin:20px 0 0 0;\"><tr><td>\
             <a href=\"{}\" style=\"display:inline-block;background:#0b1310;color:#e3c47e;text-decoration:none;\
             font-weight:600;padding:15px 24px;border-radius:14px;\">{}</a></td></tr></table>",
            escape_html(href),
            escape_html(label)
        )
    });
    let footer = format!(
        "{}{UNSUBSCRIBE_MARK}<br>{NO_REPLIES} <a href=\"{}\" style=\"color:#5b6259;\">Help</a> on {}.",
        escape_html(footer),
        escape_html(site.help),
        escape_html(site.host)
    );
    // Each placeholder of the layout is replaced once; values are escaped (braces included), so none can
    // hold a later placeholder's name. The body, whose braces are not escaped, goes last.
    LAYOUT
        .replacen("{{subject}}", &escape_html(subject), 1)
        .replacen("{{preheader}}", &escape_html(preheader), 1)
        .replacen(
            "{{icon}}",
            &format!("{}/icons/icon-192.png", escape_html(site.origin)),
            1,
        )
        .replacen("{{footer}}", &footer, 1)
        .replacen("{{button}}", &button, 1)
        .replacen("{{body}}", &body_html(markdown), 1)
}

/// The plain-text part: paragraphs, `- ` and `1. ` lists, links as `label (url)`.
pub fn text(markdown: &str, button: Option<(&str, &str)>, footer: &str, site: Site<'_>) -> String {
    let mut out = String::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut link: Option<(String, usize)> = None;
    for e in safe_events(markdown) {
        match e {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::Rule => out.push_str("----\n\n"),
            Event::Start(Tag::List(start)) => lists.push(start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&"  ".repeat(lists.len().saturating_sub(1)));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str("- "),
                }
            }
            Event::End(TagEnd::Item) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock) => {
                if lists.is_empty() {
                    out.push_str("\n\n");
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some((dest_url.into_string(), out.len()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((url, from)) = link.take() {
                    let label = out[from..].trim();
                    let url = url.strip_prefix("mailto:").unwrap_or(&url).to_owned();
                    if label != url {
                        out.push_str(&format!(" ({url})"));
                    }
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                link = Some((dest_url.into_string(), out.len()));
            }
            Event::End(TagEnd::Image) => {
                if let Some((url, _)) = link.take() {
                    out.push_str(&format!(" ({url})"));
                }
            }
            _ => {}
        }
    }
    let mut text = out.trim().to_owned();
    if let Some((label, href)) = button {
        text.push_str(&format!("\n\n{label}: {href}"));
    }
    text.push_str(&format!(
        "\n\n-- \n{footer}\n{NO_REPLIES} Help: {}\n",
        site.help
    ));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: Site<'static> = Site {
        origin: "https://baldosa.app",
        host: "baldosa.app",
        help: "https://baldosa.app/tiles/pages/help",
    };

    #[test]
    fn html_keeps_only_safe_links_and_no_raw_html() {
        let html = body_html(
            "Hi <b>there</b> [ok](https://baldosa.app/a) [bad](javascript:alert(1)) [route](/pages/x) \
             [mail](mailto:a@b.c)\n\n![pic](https://cdn.test/a.png) ![no](http://x/a.png)",
        );
        assert!(!html.contains("<b>"));
        assert!(html.contains("href=\"https://baldosa.app/a\""));
        assert!(!html.contains("javascript"));
        assert!(!html.contains("href=\"/pages/x\""));
        assert!(html.contains("route"));
        assert!(html.contains("href=\"mailto:a@b.c\""));
        assert!(html.contains("src=\"https://cdn.test/a.png\""));
        assert!(!html.contains("http://x/a.png"));
        assert!(html.contains("<p style="));
    }

    #[test]
    fn text_has_lists_and_links() {
        let t = text(
            "# Title\n\nA [link](https://baldosa.app/x) and **bold**.\n\n- one\n- two\n\n1. first\n2. second\n\nEnd.",
            Some(("Go", "https://baldosa.app/go")),
            "Why you get this.",
            SITE,
        );
        assert_eq!(
            t,
            "Title\n\nA link (https://baldosa.app/x) and bold.\n\n- one\n- two\n\n1. first\n2. second\n\nEnd.\
             \n\nGo: https://baldosa.app/go\n\n-- \nWhy you get this.\nThis address can\u{2019}t receive email. To reach us, use Help: https://baldosa.app/tiles/pages/help\n"
        );
    }

    #[test]
    fn the_layout_escapes_its_values() {
        let h = html("A <b> & \"c\"", "pre", "body", None, "foot", SITE);
        assert!(h.contains("<title>A &lt;b&gt; &amp; &quot;c&quot;</title>"));
        assert!(!h.contains("{{"));
    }
}
