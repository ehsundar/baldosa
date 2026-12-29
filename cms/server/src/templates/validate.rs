//! Checking a document against its template (cms/docs/content-templates.md §4) and projecting it for apps
//! (§8.1). Pure: whether pictures exist and belong to the author is checked by the caller.

use bui::{FormValue, Params};
use pulldown_cmark::{Event, Parser, TagEnd};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{Field, FieldType, Projected, Template};
use crate::config::DocumentLimits;

/// A field the author must fix: `(field name, message)`.
pub type Problem = (String, String);

/// A checked document: field name → value, empty optional fields left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub data: Map<String, Value>,
    /// Every picture it uses, in field order.
    pub images: Vec<Uuid>,
}

fn chars(s: &str) -> u32 {
    u32::try_from(s.chars().count()).unwrap_or(u32::MAX)
}

fn problem(f: &Field, message: impl Into<String>) -> Problem {
    (f.name.clone(), message.into())
}

/// A string value; `None` for a missing input.
fn text_of(v: Option<&FormValue>) -> Option<Result<String, ()>> {
    match v? {
        FormValue::Text(s) => Some(Ok(s.replace("\r\n", "\n"))),
        FormValue::Integer(n) => Some(Ok(n.to_string())),
        FormValue::Bool(_) | FormValue::List(_) => Some(Err(())),
    }
}

/// A `#RRGGBB` colour in upper case.
pub fn colour(s: &str) -> Option<String> {
    let hex = s.strip_prefix('#')?;
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_uppercase()))
}

fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !s.chars().any(|c| c.is_whitespace() || c.is_control())
        && !domain.contains('@')
}

/// The full link for a web address as people type it: `example.org`, `www.example.org/shop` and
/// `http://example.org` all become `https://…`. `None` when it is not a web address.
pub fn web_address(s: &str) -> Option<String> {
    let rest = match s.split_once("://") {
        Some((scheme, rest))
            if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") =>
        {
            rest
        }
        // Any `://` further on belongs to the path or the query.
        Some((before, _)) if !before.contains(['/', '?', '#']) => return None,
        _ => s.strip_prefix("//").unwrap_or(s),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let (name, port) = host.split_once(':').unwrap_or((host, "443"));
    // Other scripts need more than letters: Hindi's vowel signs, Persian's joiners. What turns the
    // direction of the text around would show another address than the one that opens.
    let foreign = |c: char| {
        !c.is_ascii()
            && !c.is_whitespace()
            && !c.is_control()
            && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let label = |l: &str| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || foreign(c))
    };
    (name.contains('.')
        && name.split('.').all(label)
        && port.chars().all(|c| c.is_ascii_digit())
        && port.parse::<u16>().is_ok()
        && !path.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| {
        // Port 80 answers http only.
        let host = host.strip_suffix(":80").unwrap_or(host);
        format!("https://{}{path}", host.to_lowercase())
    })
}

fn check_field(
    f: &Field,
    value: Option<&FormValue>,
    limits: &DocumentLimits,
    images: &mut Vec<Uuid>,
) -> Result<Option<Value>, Problem> {
    let need = |v: &Option<Value>| {
        if v.is_none() && f.required {
            Err(problem(f, format!("{} is required.", f.label)))
        } else {
            Ok(())
        }
    };
    let out = match f.kind {
        t if t.is_text() || t == FieldType::Colour || t == FieldType::Choice => {
            let raw = match text_of(value) {
                None => String::new(),
                Some(Ok(s)) => s,
                Some(Err(())) => return Err(problem(f, "This must be text.")),
            };
            let s = if t == FieldType::Markdown || t == FieldType::LongText {
                raw.trim_end().trim_start_matches('\n').to_owned()
            } else {
                raw.trim().to_owned()
            };
            if s.is_empty() {
                None
            } else {
                let s = match t {
                    FieldType::Colour => {
                        colour(&s).ok_or_else(|| problem(f, "Pick a colour (#RRGGBB)."))?
                    }
                    FieldType::Choice => {
                        if !f.options.iter().any(|o| o.value == s) {
                            return Err(problem(f, "Pick one of the options."));
                        }
                        s
                    }
                    _ => {
                        // Before the length is checked, because this can make it longer.
                        let s = if t == FieldType::Url {
                            web_address(&s).ok_or_else(|| {
                                problem(f, "This is not a web address. Try one like example.org.")
                            })?
                        } else {
                            s
                        };
                        if t == FieldType::Text && s.contains('\n') {
                            return Err(problem(f, "Use a single line."));
                        }
                        let n = chars(&s);
                        let max = f.max_chars(limits);
                        if n > max {
                            return Err(problem(f, format!("Use at most {max} characters.")));
                        }
                        if let Some(min) = f.min_len
                            && n < min
                        {
                            return Err(problem(f, format!("Use at least {min} characters.")));
                        }
                        if t == FieldType::Email && !is_email(&s) {
                            return Err(problem(f, "Enter an email address."));
                        }
                        s
                    }
                };
                Some(Value::String(s))
            }
        }
        FieldType::Number => {
            let n = match value {
                None => None,
                Some(FormValue::Integer(n)) => Some(*n),
                Some(FormValue::Text(s)) if s.trim().is_empty() => None,
                Some(FormValue::Text(s)) => Some(
                    s.trim()
                        .parse::<i64>()
                        .map_err(|_| problem(f, "Enter a whole number."))?,
                ),
                Some(_) => return Err(problem(f, "Enter a whole number.")),
            };
            if let Some(n) = n {
                if f.min.is_some_and(|m| n < m) || f.max.is_some_and(|m| n > m) {
                    return Err(problem(
                        f,
                        format!(
                            "Enter a number from {} to {}.",
                            f.min.map_or("any".into(), |m| m.to_string()),
                            f.max.map_or("any".into(), |m| m.to_string())
                        ),
                    ));
                }
                if let Some(step) = f.step.filter(|s| *s > 0)
                    && (n - f.min.unwrap_or(0)) % step != 0
                {
                    return Err(problem(f, format!("Use steps of {step}.")));
                }
            }
            n.map(Value::from)
        }
        FieldType::Boolean => match value {
            None => Some(Value::Bool(false)),
            Some(FormValue::Bool(b)) => Some(Value::Bool(*b)),
            Some(FormValue::Text(s)) if s == "true" || s == "false" => {
                Some(Value::Bool(s == "true"))
            }
            Some(_) => return Err(problem(f, "This must be yes or no.")),
        },
        FieldType::Image | FieldType::Images => {
            let ids: Vec<String> = match value {
                None => Vec::new(),
                Some(FormValue::List(l)) => l.clone(),
                Some(FormValue::Text(s)) if s.trim().is_empty() => Vec::new(),
                Some(FormValue::Text(s)) => vec![s.clone()],
                Some(_) => return Err(problem(f, "This must be pictures.")),
            };
            let mut parsed: Vec<Uuid> = Vec::with_capacity(ids.len());
            for id in &ids {
                let id: Uuid = id
                    .trim()
                    .parse()
                    .map_err(|_| problem(f, "A picture is not recognised. Upload it again."))?;
                if parsed.contains(&id) {
                    return Err(problem(f, "A picture is there twice."));
                }
                parsed.push(id);
            }
            let n = u32::try_from(parsed.len()).unwrap_or(u32::MAX);
            let (min, max) = (f.min_images(), f.max_images(limits));
            if n < min {
                return Err(problem(
                    f,
                    if min == 1 {
                        "Add a picture.".to_owned()
                    } else {
                        format!("Add at least {min} pictures.")
                    },
                ));
            }
            if n > max {
                return Err(problem(f, format!("Use at most {max} pictures.")));
            }
            images.extend(parsed.iter().copied());
            if parsed.is_empty() {
                None
            } else if f.kind == FieldType::Image {
                Some(Value::String(parsed[0].to_string()))
            } else {
                Some(Value::Array(
                    parsed
                        .iter()
                        .map(|i| Value::String(i.to_string()))
                        .collect(),
                ))
            }
        }
        _ => None,
    };
    need(&out)?;
    Ok(out)
}

/// Checks `params` (a form, or an app's JSON as form values) against `template`. Every problem is
/// reported, one per field.
pub fn check(
    template: &Template,
    params: &Params,
    limits: &DocumentLimits,
) -> Result<Checked, Vec<Problem>> {
    let mut data = Map::new();
    let mut images = Vec::new();
    let mut problems = Vec::new();
    for f in &template.fields {
        match check_field(f, params.get(&f.name), limits, &mut images) {
            Ok(Some(v)) => {
                data.insert(f.name.clone(), v);
            }
            Ok(None) => {}
            Err(p) => problems.push(p),
        }
    }
    if problems.is_empty()
        && serde_json::to_vec(&data).map_or(usize::MAX, |b| b.len()) > limits.document_bytes
        && let Some(f) = template.fields.first()
    {
        problems.push(problem(
            f,
            "This is too long altogether. Shorten some fields.",
        ));
    }
    if problems.is_empty() {
        Ok(Checked { data, images })
    } else {
        Err(problems)
    }
}

/// Stored data as form values (to fill the edit form, or re-check an app's JSON).
pub fn to_params(template: &Template, data: &Map<String, Value>) -> Params {
    let mut p = Params::new();
    for f in &template.fields {
        let Some(v) = data.get(&f.name) else { continue };
        let fv = match v {
            Value::String(s) if f.kind == FieldType::Image => FormValue::List(vec![s.clone()]),
            Value::String(s) => FormValue::Text(s.clone()),
            Value::Bool(b) => FormValue::Bool(*b),
            Value::Number(n) => match n.as_i64() {
                Some(n) => FormValue::Integer(n),
                None => continue,
            },
            Value::Array(a) => FormValue::List(
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect(),
            ),
            _ => continue,
        };
        p.insert(f.name.clone(), fv);
    }
    p
}

/// An app's JSON object as form values (internal API).
pub fn json_params(v: &Map<String, Value>) -> Option<Params> {
    let mut p = Params::new();
    for (k, v) in v {
        let fv = match v {
            Value::Null => continue,
            Value::String(s) => FormValue::Text(s.clone()),
            Value::Bool(b) => FormValue::Bool(*b),
            Value::Number(n) => FormValue::Integer(n.as_i64()?),
            Value::Array(a) => FormValue::List(
                a.iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()?,
            ),
            Value::Object(_) => return None,
        };
        p.insert(k.clone(), fv);
    }
    Some(p)
}

/// The image ids a field holds.
pub fn image_ids(data: &Map<String, Value>, field: &str) -> Vec<Uuid> {
    match data.get(field) {
        Some(Value::String(s)) => s.parse().ok().into_iter().collect(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().and_then(|s| s.parse().ok()))
            .collect(),
        _ => Vec::new(),
    }
}

/// Markdown as plain text: paragraphs separated by blank lines, at most `max` characters.
pub fn plain(markdown: &str, max: usize) -> String {
    let mut out = String::new();
    for e in Parser::new(markdown) {
        match e {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                out.push_str("\n\n");
            }
            _ => {}
        }
    }
    let t = out.trim();
    if t.chars().count() > max {
        t.chars().take(max).collect()
    } else {
        t.to_owned()
    }
}

/// What a projected picture says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFacts {
    pub status: String,
    pub accent_color: Option<String>,
    pub master_sha256: Option<String>,
}

/// The template's projection of `data` (cms/docs/content-templates.md §8.1): what apps keep.
pub fn project(
    template: &Template,
    data: &Map<String, Value>,
    limits: &DocumentLimits,
    image: impl Fn(Uuid) -> Option<ImageFacts>,
) -> Value {
    let mut out = Map::new();
    for (name, p) in &template.projection {
        let v = match p {
            Projected::Field(f) => data.get(f).cloned().unwrap_or(Value::Null),
            Projected::Plain(f) => data
                .get(f)
                .and_then(Value::as_str)
                .map_or(Value::Null, |s| {
                    Value::String(plain(s, limits.projection_text_chars))
                }),
            Projected::ImageAt(f, i) => {
                image_ids(data, f)
                    .get(*i)
                    .map_or(Value::Null, |id| match image(*id) {
                        Some(facts) => json!({
                            "id": id,
                            "status": facts.status,
                            "accent_color": facts.accent_color,
                            "master_sha256": facts.master_sha256,
                        }),
                        None => json!({ "id": id, "status": "missing" }),
                    })
            }
        };
        out.insert(name.clone(), v);
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, templates::Templates};

    fn setup() -> (Templates, DocumentLimits) {
        let l = Config::defaults().unwrap().limits.documents;
        (Templates::load(&l).unwrap(), l)
    }

    fn params(v: &[(&str, FormValue)]) -> Params {
        v.iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    #[test]
    fn an_ad_is_checked_field_by_field() {
        let (t, l) = setup();
        let ad = t.get("tiles.ad").unwrap();
        let id = Uuid::now_v7();
        let ok = check(
            ad,
            &params(&[
                ("images", FormValue::List(vec![id.to_string()])),
                ("title", "  Fresh bread ".into()),
                ("description", "Every morning.\r\nFrom 7.".into()),
                ("link_url", "".into()),
                ("accent", "#a1b2c3".into()),
                ("version", FormValue::Integer(3)),
            ]),
            &l,
        )
        .unwrap();
        assert_eq!(ok.images, vec![id]);
        assert_eq!(ok.data["title"], "Fresh bread");
        assert_eq!(ok.data["description"], "Every morning.\nFrom 7.");
        assert_eq!(ok.data["accent"], "#A1B2C3");
        assert!(!ok.data.contains_key("link_url"));
        assert_eq!(
            to_params(ad, &ok.data)["images"],
            FormValue::List(vec![id.to_string()])
        );

        let bad = check(
            ad,
            &params(&[
                ("title", "x".repeat(61).into()),
                ("link_url", "my website".into()),
                ("accent", "red".into()),
            ]),
            &l,
        )
        .unwrap_err();
        let fields: Vec<&str> = bad.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(fields, ["images", "title", "link_url", "accent"]);
        let dup = check(
            ad,
            &params(&[
                (
                    "images",
                    FormValue::List(vec![id.to_string(), id.to_string()]),
                ),
                ("title", "t".into()),
            ]),
            &l,
        )
        .unwrap_err();
        assert_eq!(dup[0].1, "A picture is there twice.");
    }

    #[test]
    fn a_body_projects_as_plain_text() {
        let (t, l) = setup();
        let body = t.get("todos.task-body").unwrap();
        let c = check(
            body,
            &params(&[("body", "# Plan\n\n- *one*\n- two".into())]),
            &l,
        )
        .unwrap();
        assert_eq!(
            project(body, &c.data, &l, |_| None),
            json!({ "body": "# Plan\n\n- *one*\n- two", "text": "Plan\n\none\n\ntwo" })
        );
        // An empty body is fine (not required) and projects as null.
        let e = check(body, &Params::new(), &l).unwrap();
        assert_eq!(
            project(body, &e.data, &l, |_| None),
            json!({ "body": null, "text": null })
        );
    }

    #[test]
    fn the_tile_image_projects_its_facts() {
        let (t, l) = setup();
        let ad = t.get("tiles.ad").unwrap();
        let id = Uuid::now_v7();
        let c = check(
            ad,
            &params(&[
                ("images", FormValue::List(vec![id.to_string()])),
                ("title", "T".into()),
            ]),
            &l,
        )
        .unwrap();
        let p = project(ad, &c.data, &l, |i| {
            (i == id).then(|| ImageFacts {
                status: "ready".into(),
                accent_color: Some("#112233".into()),
                master_sha256: Some("ab".into()),
            })
        });
        assert_eq!(p["tile_image"]["status"], "ready");
        assert_eq!(p["title"], "T");
        assert_eq!(p["accent"], Value::Null);
    }

    #[test]
    fn a_web_address_needs_no_https() {
        for (typed, full) in [
            ("example.org", "https://example.org"),
            ("Example.org/Shop", "https://example.org/Shop"),
            ("www.example.org?a=b#c", "https://www.example.org?a=b#c"),
            ("http://example.org", "https://example.org"),
            ("HTTPS://example.org/x", "https://example.org/x"),
            ("//example.org", "https://example.org"),
            ("example.org:8443/x", "https://example.org:8443/x"),
            ("http://example.org:80/x", "https://example.org/x"),
            (
                "example.org/?u=http://a.b",
                "https://example.org/?u=http://a.b",
            ),
            ("año.es", "https://año.es"),
            ("हिन्दी.भारत", "https://हिन्दी.भारत"),
            ("نامه\u{200c}ای.com", "https://نامه\u{200c}ای.com"),
            ("https://example.com/x?y", "https://example.com/x?y"),
        ] {
            assert_eq!(web_address(typed).as_deref(), Some(full), "{typed}");
        }
        for wrong in [
            "my website",
            "example",
            "https://",
            "https://localhost",
            "ftp://example.org",
            "javascript:alert(1)",
            "javascript:alert.call(1)",
            "ana@example.org",
            "https://user@evil.example",
            "example.org/a b",
            "example..org",
            ".org",
            "example.org:port",
            "example.org:+80",
            "moc\u{202e}.example.org",
        ] {
            assert_eq!(web_address(wrong), None, "{wrong}");
        }
        let (t, l) = setup();
        let ad = t.get("tiles.ad").unwrap();
        let ok = check(
            ad,
            &params(&[
                ("images", FormValue::List(vec![Uuid::now_v7().to_string()])),
                ("title", "T".into()),
                ("link_url", " example.org ".into()),
            ]),
            &l,
        )
        .unwrap();
        assert_eq!(ok.data["link_url"], "https://example.org");
    }

    #[test]
    fn small_checks() {
        assert!(is_email("a@b.co"));
        assert!(!is_email("a b@c.de"));
        assert_eq!(colour("#abcdef").as_deref(), Some("#ABCDEF"));
        assert_eq!(plain("a **b**", 2), "a ");
    }
}
