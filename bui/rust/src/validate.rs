//! Validation (`bui/docs/server-driven-ui.md` §5, §10, §15).
//!
//! Two halves:
//!
//! - **Documents**: [`Screen::validate`] checks what the type system cannot — URL allow-lists, routes,
//!   action ids, colours, keys, form structure, rule consistency, island fallbacks and the document
//!   size cap. Screen builders run it in tests (and debug builds); it never touches user input.
//! - **Form values**: [`Form::check`] applies the same declarative rules clients use, authoritatively,
//!   to submitted values. Domain rules run on top in the action handler.
//!
//! Caps come from `[limits]` through the arguments; nothing here hard-codes a limit.

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;

use crate::{
    actions::{Action, Params},
    components::{
        Button, ChoiceStyle, Component, Form, MAX_ROW_INDENT, Row, RowLeading, SquaresStyle,
        TextRules,
    },
    islands::{EditorProps, Island},
    result::ActionResult,
    screen::Screen,
    values::{Colour, FormValue},
};

/// Settings for document validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    /// Largest serialised document, in bytes (`limits.api.bui_screen_bytes`).
    pub max_document_bytes: usize,
    /// Hosts whose media URLs may use plain `http` (local MinIO, e.g. `localhost:9000`). Empty in
    /// production.
    pub insecure_media_hosts: Vec<String>,
}

/// How serious an [`Issue`] is (`bui/docs/server-driven-ui.md` §15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth fixing but safe to serve: the document size cap.
    Advisory,
    /// Never served: a URL or route outside the allow-lists, a broken structure, a bad id or key.
    Error,
}

/// One problem found in a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Where: e.g. `body[0].children[2]`.
    pub path: String,
    pub message: String,
    pub severity: Severity,
}

/// A document failed validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid BUI document: {}", .issues.iter().map(|i| format!("{}: {}", i.path, i.message)).collect::<Vec<_>>().join("; "))]
pub struct InvalidDocument {
    pub issues: Vec<Issue>,
}

impl InvalidDocument {
    /// `true` when every issue is [`Severity::Advisory`], so release builds may log and serve it.
    pub fn is_advisory_only(&self) -> bool {
        self.issues.iter().all(|i| i.severity == Severity::Advisory)
    }
}

/// What a URL is used for; decides the allowed schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlUse {
    /// `open_url`: `https`, `mailto`, `tel`.
    External,
    /// `share`: `https`.
    Share,
    /// Pictures: `https`, or `http` for hosts in [`Policy::insecure_media_hosts`].
    Media,
}

/// Checks a URL against the allow-list for its use (§10).
pub fn check_url(url: &str, used_for: UrlUse, policy: &Policy) -> Result<(), String> {
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("URL {url:?} is empty or contains whitespace"));
    }
    let lower = url.to_ascii_lowercase();
    let host_of = |rest: &str| -> Option<String> {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        (!authority.is_empty() && !authority.contains('@')).then(|| authority.to_owned())
    };
    let ok = if let Some(rest) = lower.strip_prefix("https://") {
        host_of(rest).is_some()
    } else if let Some(rest) = lower.strip_prefix("http://") {
        used_for == UrlUse::Media
            && host_of(rest).is_some_and(|h| {
                policy
                    .insecure_media_hosts
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case(&h))
            })
    } else if let Some(rest) = lower.strip_prefix("mailto:") {
        used_for == UrlUse::External && rest.contains('@')
    } else if let Some(rest) = lower.strip_prefix("tel:") {
        used_for == UrlUse::External
            && !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_digit() || "+-(). ".contains(c))
    } else {
        false
    };
    if ok {
        Ok(())
    } else {
        Err(format!("URL {url:?} is not allowed here ({used_for:?})"))
    }
}

/// Checks a route: path-like, starting with a single `/`.
pub fn check_route(route: &str) -> Result<(), String> {
    let ok = route.starts_with('/')
        && !route.starts_with("//")
        && !route
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "route {route:?} must start with one `/` and contain no spaces"
        ))
    }
}

/// Checks an action id: dotted lower-case words, e.g. `rental.create`, `admin.voucher.create`.
pub fn check_action_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id
            .split('.')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
    if ok {
        Ok(())
    } else {
        Err(format!("action id {id:?} must be dotted lower-case words"))
    }
}

/// Checks that a `pattern` is a simple anchored regex (`^…$`) without look-around or back-references.
pub fn check_pattern(pattern: &str) -> Result<regex::Regex, String> {
    let anchored = pattern.starts_with('^')
        && pattern.ends_with('$')
        && !pattern.ends_with("\\$")
        && pattern.len() >= 2;
    if !anchored {
        return Err(format!("pattern {pattern:?} must be anchored with ^…$"));
    }
    let bytes = pattern.as_bytes();
    for (i, w) in bytes.windows(2).enumerate() {
        let escaped = i > 0 && bytes[i - 1] == b'\\';
        if w == b"(?" && !escaped && bytes.get(i + 2) != Some(&b':') {
            return Err(format!(
                "pattern {pattern:?} uses a group flag or look-around"
            ));
        }
    }
    regex::Regex::new(pattern).map_err(|e| format!("pattern {pattern:?} does not compile: {e}"))
}

/// What an empty input says. A label that is a question ("What's wrong with it?") is answered.
fn missing(label: &str) -> String {
    if label.ends_with('?') {
        "Please answer this one.".to_owned()
    } else {
        format!("{label} is required.")
    }
}

/// Applies declarative text rules to a submitted value. Lengths count Unicode code points.
/// Messages are British English and name the field and the cap (`tiles/docs/limits.md` §1).
pub fn check_text(rules: &TextRules, label: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return if rules.required {
            Err(missing(label))
        } else {
            Ok(())
        };
    }
    let len = value.chars().count();
    if let Some(min) = rules.min_len
        && len < min as usize
    {
        return Err(format!("{label} must be at least {min} characters."));
    }
    if let Some(max) = rules.max_len
        && len > max as usize
    {
        return Err(format!("{label} must be {max} characters or fewer."));
    }
    if let Some(pattern) = &rules.pattern {
        let re = check_pattern(pattern).map_err(|_| format!("{label} cannot be checked."))?;
        if !re.is_match(value) {
            return Err(rules
                .pattern_message
                .clone()
                .unwrap_or_else(|| format!("{label} is not in the expected format.")));
        }
    }
    Ok(())
}

/// Field errors keyed by input `name` (first error per field), as in `ActionResult::Invalid`.
pub type FieldErrors = BTreeMap<String, String>;

impl Form {
    /// Checks submitted `values` against the form's inputs and their declarative rules.
    ///
    /// Text inputs and `colour_picker` take strings, `toggle` a boolean, `stepper` an integer in range
    /// and on a step from `min`, `choice` one of its option values, `image_upload` a list of ids
    /// within `min..=max`. Missing optional values are fine; `hidden` values and names not in the form
    /// are left to the handler.
    pub fn check(&self, values: &Params) -> Result<(), FieldErrors> {
        let mut errors = FieldErrors::new();
        let mut stack: Vec<&Component> = self.children.iter().collect();
        while let Some(c) = stack.pop() {
            if let Some((name, message)) = check_input(c, values) {
                errors.entry(name.to_owned()).or_insert(message);
            }
            if !matches!(c, Component::Native(_)) {
                stack.extend(c.children());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// [`Form::check`] as an `ActionResult::Invalid` (with `banner_text`); `None` when valid.
    pub fn invalid_result(&self, values: &Params, banner_text: &str) -> Option<ActionResult> {
        self.check(values)
            .err()
            .map(|errors| ActionResult::invalid(errors, banner_text))
    }
}

fn holds_input(nodes: &[Component]) -> bool {
    nodes.iter().any(|c| {
        c.input_name().is_some()
            || matches!(c, Component::Form(_))
            || c.children()
                .into_iter()
                .any(|c| holds_input(std::slice::from_ref(c)))
    })
}

fn check_input<'a>(c: &'a Component, values: &Params) -> Option<(&'a str, String)> {
    let wrong_type = |label: &str| format!("{label} has the wrong type.");
    match c {
        Component::TextField(f) => check_string(values.get(&f.name), &f.rules, &f.label)
            .err()
            .map(|m| (f.name.as_str(), m)),
        Component::TextArea(f) => check_string(values.get(&f.name), &f.rules, &f.label)
            .err()
            .map(|m| (f.name.as_str(), m)),
        Component::Choice(f) => {
            let err = match values.get(&f.name) {
                None => f.required.then(|| missing(&f.label)),
                Some(FormValue::Text(v)) if v.is_empty() => f.required.then(|| missing(&f.label)),
                Some(FormValue::Text(v)) => (!f.options.iter().any(|o| &o.value == v))
                    .then(|| format!("Choose one of the options for {}.", f.label)),
                Some(_) => Some(wrong_type(&f.label)),
            };
            err.map(|m| (f.name.as_str(), m))
        }
        Component::Toggle(f) => match values.get(&f.name) {
            None | Some(FormValue::Bool(_)) => None,
            Some(_) => Some((f.name.as_str(), wrong_type(&f.label))),
        },
        Component::Stepper(f) => {
            let err = match values.get(&f.name) {
                None => None,
                Some(FormValue::Integer(v)) if *v < f.min || *v > f.max => Some(format!(
                    "{} must be between {} and {}.",
                    f.label, f.min, f.max
                )),
                Some(FormValue::Integer(v)) if f.step > 0 && (v - f.min) % f.step != 0 => {
                    Some(format!("{} must be in steps of {}.", f.label, f.step))
                }
                Some(FormValue::Integer(_)) => None,
                Some(_) => Some(wrong_type(&f.label)),
            };
            err.map(|m| (f.name.as_str(), m))
        }
        Component::Native(n) => match &n.island {
            Island::ColourPicker(p) => {
                let err = match values.get(&p.name) {
                    None => p.required.then(|| missing(&p.label)),
                    Some(FormValue::Text(v)) if v.is_empty() => {
                        p.required.then(|| missing(&p.label))
                    }
                    Some(FormValue::Text(v)) => Colour::parse(v)
                        .is_none()
                        .then(|| format!("{} must be a colour like #1A2B3C.", p.label)),
                    Some(_) => Some(wrong_type(&p.label)),
                };
                err.map(|m| (p.name.as_str(), m))
            }
            Island::ImageUpload(p) => {
                let count = match values.get(&p.name) {
                    None => Some(0),
                    Some(FormValue::List(ids)) => Some(ids.len()),
                    Some(_) => None,
                };
                let err = match count {
                    None => Some(wrong_type(&p.label)),
                    Some(n) if n < p.min as usize => Some(if p.min == 1 {
                        format!("{} needs at least 1 image.", p.label)
                    } else {
                        format!("{} needs at least {} images.", p.label, p.min)
                    }),
                    Some(n) if n > p.max as usize => {
                        Some(format!("{} can have up to {} images.", p.label, p.max))
                    }
                    Some(_) => None,
                };
                err.map(|m| (p.name.as_str(), m))
            }
            _ => None,
        },
        _ => None,
    }
}

fn check_string(value: Option<&FormValue>, rules: &TextRules, label: &str) -> Result<(), String> {
    match value {
        None => check_text(rules, label, ""),
        Some(FormValue::Text(v)) => check_text(rules, label, v),
        Some(_) => Err(format!("{label} has the wrong type.")),
    }
}

// --- Document validation ----------------------------------------------------------------------

impl Screen {
    /// Checks the document (see module docs). Returns every issue found.
    pub fn validate(&self, policy: &Policy) -> Result<(), InvalidDocument> {
        let mut v = Validator::new(policy);
        match self.bui.parse::<crate::BuiVersion>() {
            Ok(ver) if ver >= crate::BuiVersion::V1_0 && ver <= crate::BuiVersion::CURRENT => {}
            _ => v.issue(
                "bui",
                format!("version must be 1.0 to {}", crate::BUI_VERSION),
            ),
        }
        if self.id.is_empty() {
            v.issue("id", "must not be empty");
        }
        if let Err(e) = check_route(&self.route) {
            v.issue("route", e);
        }
        if let Some(name) = self.document.as_ref().and_then(|d| d.file_name.as_deref()) {
            if name.trim().is_empty() {
                v.issue("document.file_name", "must not be empty");
            } else if name.chars().count() > crate::MAX_FILE_NAME_CHARS {
                v.issue(
                    "document.file_name",
                    format!("at most {} characters", crate::MAX_FILE_NAME_CHARS),
                );
            } else if name.chars().any(char::is_control) {
                v.issue("document.file_name", "must not hold control characters");
            }
        }
        if let Some(r) = &self.refresh {
            for (i, k) in r.keys.iter().enumerate() {
                if !k.is_valid() {
                    v.issue(&format!("refresh.keys[{i}]"), format!("bad key {:?}", k.0));
                }
            }
        }
        // Form ids first, so footer `submit { form }` can reference a body form.
        for c in self.walk() {
            if let Component::Form(f) = c
                && !v.form_ids.insert(f.id.clone())
            {
                v.issue(&format!("form {:?}", f.id), "duplicate form id");
            }
        }
        for (part, list) in [
            ("toolbar", &self.toolbar),
            ("body", &self.body),
            ("footer", &self.footer),
        ] {
            for (i, c) in list.iter().enumerate() {
                v.component(&format!("{part}[{i}]"), c, None);
            }
        }
        match serde_json::to_vec(self) {
            Ok(bytes)
                if policy.max_document_bytes > 0 && bytes.len() > policy.max_document_bytes =>
            {
                v.advisory(
                    "",
                    format!(
                        "document is {} bytes; the cap is {} (paginate lists)",
                        bytes.len(),
                        policy.max_document_bytes
                    ),
                )
            }
            Ok(_) => {}
            Err(e) => v.issue("", format!("does not serialise: {e}")),
        }
        v.finish()
    }
}

impl ActionResult {
    /// Checks the result (and a `replace` screen) like [`Screen::validate`].
    pub fn validate(&self, policy: &Policy) -> Result<(), InvalidDocument> {
        let mut v = Validator::new(policy);
        match self {
            ActionResult::Ok {
                invalidate,
                published,
                then,
                ..
            } => {
                v.keys("invalidate", invalidate);
                for k in published.keys() {
                    let ok = k
                        .strip_prefix("chunk:")
                        .and_then(|r| r.split_once(','))
                        .is_some_and(|(x, y)| x.parse::<i32>().is_ok() && y.parse::<i32>().is_ok());
                    if !ok {
                        v.issue("published", format!("bad key {k:?}; expected chunk:cx,cy"));
                    }
                }
                if let Some(a) = then {
                    v.action("then", a, None);
                }
            }
            ActionResult::Invalid {
                field_errors,
                banner,
            } => {
                if field_errors.is_empty() && banner.is_none() {
                    v.issue("", "invalid needs field_errors or a banner");
                }
                if let Some(b) = banner.as_ref().and_then(|b| b.button.as_ref()) {
                    v.button("banner.button", b, None);
                }
            }
            ActionResult::Error {
                code,
                banner,
                invalidate,
                then,
            } => {
                if code.is_empty() {
                    v.issue("code", "must not be empty");
                }
                if let Some(b) = &banner.button {
                    v.button("banner.button", b, None);
                }
                v.keys("invalidate", invalidate);
                if let Some(a) = then {
                    v.action("then", a, None);
                }
            }
            ActionResult::Replace {
                screen, invalidate, ..
            } => {
                v.keys("invalidate", invalidate);
                if let Err(e) = screen.validate(policy) {
                    v.issues.extend(e.issues.into_iter().map(|i| Issue {
                        path: format!("screen.{}", i.path),
                        ..i
                    }));
                }
            }
        }
        v.finish()
    }
}

struct Validator<'p> {
    policy: &'p Policy,
    issues: Vec<Issue>,
    form_ids: BTreeSet<String>,
}

impl<'p> Validator<'p> {
    fn new(policy: &'p Policy) -> Self {
        Self {
            policy,
            issues: Vec::new(),
            form_ids: BTreeSet::new(),
        }
    }

    fn finish(self) -> Result<(), InvalidDocument> {
        if self.issues.is_empty() {
            Ok(())
        } else {
            Err(InvalidDocument {
                issues: self.issues,
            })
        }
    }

    fn issue(&mut self, path: &str, message: impl Into<String>) {
        self.issues.push(Issue {
            path: path.to_owned(),
            message: message.into(),
            severity: Severity::Error,
        });
    }

    fn advisory(&mut self, path: &str, message: impl Into<String>) {
        self.issues.push(Issue {
            path: path.to_owned(),
            message: message.into(),
            severity: Severity::Advisory,
        });
    }

    fn url(&mut self, path: &str, url: &str, used_for: UrlUse) {
        if let Err(e) = check_url(url, used_for, self.policy) {
            self.issue(path, e);
        }
    }

    fn keys(&mut self, path: &str, keys: &[crate::Key]) {
        for (i, k) in keys.iter().enumerate() {
            if !k.is_valid() {
                self.issue(&format!("{path}[{i}]"), format!("bad key {:?}", k.0));
            }
        }
    }

    fn colour(&mut self, path: &str, c: &Colour) {
        if !c.is_valid() {
            self.issue(path, format!("colour {:?} must be #RRGGBB", c.0));
        }
    }

    /// A fallback (of an island or an `embed`) may only use core components.
    fn core_only(&mut self, path: &str, fallback: &Component) {
        let mut stack = vec![fallback];
        while let Some(f) = stack.pop() {
            if !f.is_core() {
                self.issue(
                    path,
                    format!(
                        "fallbacks may only use core components, not {}",
                        f.type_name()
                    ),
                );
            }
            stack.extend(f.children());
        }
    }

    fn label(&mut self, path: &str, label: &str) {
        if label.trim().is_empty() {
            self.issue(path, "label must not be empty");
        }
    }

    /// `form` is the enclosing form, if any.
    fn action(&mut self, path: &str, a: &Action, form: Option<&str>) {
        match a {
            Action::Navigate { route, .. } => {
                if let Err(e) = check_route(route) {
                    self.issue(path, e);
                }
            }
            Action::Submit {
                action_id,
                form: target,
                ..
            } => {
                if let Err(e) = check_action_id(action_id) {
                    self.issue(path, e);
                }
                match (target, form) {
                    (Some(t), _) if !self.form_ids.contains(t) => {
                        self.issue(path, format!("submit names unknown form {t:?}"));
                    }
                    (None, None) => self.issue(path, "submit outside a form must name a form"),
                    _ => {}
                }
            }
            Action::Call { action_id, .. } => {
                if let Err(e) = check_action_id(action_id) {
                    self.issue(path, e);
                }
            }
            Action::OpenUrl { url, .. } => self.url(path, url, UrlUse::External),
            Action::Share { url, .. } => self.url(path, url, UrlUse::Share),
            Action::Copy { text, toast } => {
                if text.is_empty() || toast.is_empty() {
                    self.issue(path, "copy needs text and toast");
                }
            }
            Action::Refresh { keys } => self.keys(path, keys),
            Action::SignIn { then: Some(then) } => self.action(&format!("{path}.then"), then, form),
            Action::Print {
                fallback: Some(fallback),
            } => self.action(&format!("{path}.fallback"), fallback, form),
            Action::Dismiss {}
            | Action::GridFocus { .. }
            | Action::SignIn { then: None }
            | Action::SignOut {}
            | Action::Print { fallback: None } => {}
        }
    }

    fn link_action(&mut self, path: &str, a: &Action) {
        if !matches!(a, Action::Navigate { .. } | Action::OpenUrl { .. }) {
            self.issue(path, "links may only navigate or open_url");
        }
        self.action(path, a, None);
    }

    fn button(&mut self, path: &str, b: &Button, form: Option<&str>) {
        self.label(path, &b.label);
        self.action(&format!("{path}.action"), &b.action, form);
    }

    fn row(&mut self, path: &str, r: &Row, form: Option<&str>) {
        if let Some(RowLeading::Check { action, .. }) = &r.leading {
            self.action(&format!("{path}.leading.action"), action, form);
        }
        if r.indent > MAX_ROW_INDENT {
            self.issue(path, format!("indent must be at most {MAX_ROW_INDENT}"));
        }
        for (i, b) in r.badges.iter().enumerate() {
            self.label(&format!("{path}.badges[{i}]"), &b.text);
        }
        if let Some(RowLeading::Image { url, .. } | RowLeading::Avatar { url: Some(url), .. }) =
            &r.leading
        {
            self.url(&format!("{path}.leading"), url, UrlUse::Media);
        }
        if let Some(RowLeading::Colour { colour }) = &r.leading {
            self.colour(&format!("{path}.leading"), colour);
        }
        if let Some(a) = &r.action {
            self.action(&format!("{path}.action"), a, form);
        }
    }

    fn rules(&mut self, path: &str, rules: &TextRules) {
        if let (Some(min), Some(max)) = (rules.min_len, rules.max_len)
            && min > max
        {
            self.issue(path, format!("min_len {min} > max_len {max}"));
        }
        if let Some(p) = &rules.pattern
            && let Err(e) = check_pattern(p)
        {
            self.issue(path, e);
        }
    }

    fn editor(&mut self, path: &str, p: &EditorProps) {
        self.label(path, &p.label);
        let word = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
        };
        if p.name.is_empty() {
            self.issue(path, "an editor needs a name");
        }
        let mut kinds = BTreeSet::new();
        for (i, b) in p.blocks.iter().enumerate() {
            let at = format!("{path}.blocks[{i}]");
            self.label(&at, &b.label);
            if !word(&b.kind) || !kinds.insert(&b.kind) {
                self.issue(&at, "block types must be unique lower-case words");
            }
            let names: BTreeSet<_> = b.fields.iter().map(|f| &f.name).collect();
            if b.fields.is_empty() || names.len() != b.fields.len() {
                self.issue(&at, "a block needs fields with unique names");
            }
            for f in &b.fields {
                self.label(&at, &f.label);
            }
        }
        if let Some(images) = &p.images
            && (!images.endpoint.starts_with("/v1/")
                || images.endpoint.contains("..")
                || check_route(&images.endpoint).is_err())
        {
            // The app's own API: it is called with the person's token.
            self.issue(path, "images need an endpoint under /v1/");
        }
        if let Some(a) = &p.autosave
            && let Err(e) = check_action_id(&a.action_id)
        {
            self.issue(path, e);
        }
    }

    fn component(&mut self, path: &str, c: &Component, form: Option<&str>) {
        let names = |f: &Form| {
            let mut seen = BTreeSet::new();
            let mut dupes = Vec::new();
            let mut stack: Vec<&Component> = f.children.iter().collect();
            while let Some(c) = stack.pop() {
                if let Some(n) = c.input_name()
                    && !seen.insert(n.to_owned())
                {
                    dupes.push(n.to_owned());
                }
                if !matches!(c, Component::Native(_)) {
                    stack.extend(c.children());
                }
            }
            dupes
        };
        if c.input_name().is_some() && form.is_none() {
            self.issue(path, format!("{} must be inside a form", c.type_name()));
        }
        match c {
            Component::Form(f) => {
                if form.is_some() {
                    self.issue(path, "forms cannot be nested");
                }
                for d in names(f) {
                    self.issue(path, format!("duplicate input name {d:?}"));
                }
                if let Some(a) = &f.submit {
                    self.action(&format!("{path}.submit"), a, Some(&f.id));
                }
                for (i, child) in f.children.iter().enumerate() {
                    self.component(&format!("{path}.children[{i}]"), child, Some(&f.id));
                }
                return;
            }
            Component::List(l) => {
                if let Some(next) = &l.next
                    && let Err(e) = check_route(next)
                {
                    self.issue(&format!("{path}.next"), e);
                }
                if l.next.is_some() && l.id.is_none() {
                    self.issue(path, "a paginated list needs an id");
                }
                for (i, r) in l.rows.iter().enumerate() {
                    self.row(&format!("{path}.rows[{i}]"), r, form);
                }
            }
            Component::Row(r) => self.row(path, r, form),
            Component::Card(card) => {
                if let Some(a) = &card.action {
                    self.action(&format!("{path}.action"), a, form);
                }
            }
            Component::Text(_) | Component::Spacer(_) | Component::Divider(_) => {}
            Component::Section(s) => {
                if s.folded && s.title.is_none() {
                    self.issue(path, "a folded section needs a title");
                }
            }
            Component::VStack(_) | Component::HStack(_) => {}
            Component::RichText(t) => {
                for (i, s) in t.spans.iter().enumerate() {
                    if let Some(a) = &s.link {
                        self.link_action(&format!("{path}.spans[{i}].link"), a);
                    }
                }
            }
            Component::Image(img) => {
                self.url(&format!("{path}.url"), &img.url, UrlUse::Media);
                if let Some(p) = &img.placeholder {
                    self.colour(&format!("{path}.placeholder"), p);
                }
            }
            Component::Badge(b) => self.label(path, &b.text),
            Component::Avatar(a) => {
                if let Some(url) = &a.url {
                    self.url(&format!("{path}.url"), url, UrlUse::Media);
                }
            }
            Component::KeyValue(kv) => {
                for (i, item) in kv.items.iter().enumerate() {
                    if let crate::DisplayValue::Colour { value } = &item.value {
                        self.colour(&format!("{path}.items[{i}]"), value);
                    }
                }
            }
            Component::CoinAmount(_) => {}
            Component::ColourSwatch(s) => self.colour(&format!("{path}.colour"), &s.colour),
            Component::EmptyState(e) => {
                if let Some(b) = &e.button {
                    self.button(&format!("{path}.button"), b, form);
                }
            }
            Component::Banner(b) => {
                if let Some(b) = &b.button {
                    self.button(&format!("{path}.button"), b, form);
                }
            }
            Component::TextField(f) => self.rules(path, &f.rules),
            Component::TextArea(f) => self.rules(path, &f.rules),
            Component::Choice(ch) => {
                if ch.options.is_empty() {
                    self.issue(path, "choice needs options");
                }
                let unique: BTreeSet<_> = ch.options.iter().map(|o| &o.value).collect();
                if unique.len() != ch.options.len() {
                    self.issue(path, "choice option values must be unique");
                }
                if let Some(v) = &ch.value
                    && !unique.contains(v)
                {
                    self.issue(path, format!("value {v:?} is not an option"));
                }
                for (i, o) in ch.options.iter().enumerate() {
                    let p = format!("{path}.options[{i}]");
                    match &o.image {
                        Some(url) => self.url(&format!("{p}.image"), url, UrlUse::Media),
                        None if ch.style == ChoiceStyle::Pictures => {
                            self.issue(&p, "an option of a pictures choice needs an image");
                        }
                        None => {}
                    }
                    // Hidden ones would be sent or lost depending on the option.
                    if holds_input(&o.shows) {
                        self.issue(&format!("{p}.shows"), "an option cannot show inputs");
                    }
                }
            }
            Component::Toggle(t) => {
                if let Some(a) = &t.on_change {
                    let p = format!("{path}.on_change");
                    if !matches!(a, Action::Submit { .. }) {
                        self.issue(&p, "a toggle's on_change is a submit");
                    }
                    self.action(&p, a, form);
                }
            }
            Component::Hidden(_) => {}
            Component::Stepper(s) => {
                if s.step <= 0 || s.min > s.max || s.value < s.min || s.value > s.max {
                    self.issue(path, "stepper needs step > 0 and min ≤ value ≤ max");
                }
            }
            Component::Button(b) => self.button(path, b, form),
            Component::IconButton(b) => {
                self.label(path, &b.label);
                self.action(&format!("{path}.action"), &b.action, form);
            }
            Component::Link(l) => {
                self.label(path, &l.label);
                self.link_action(&format!("{path}.action"), &l.action);
            }
            Component::Menu(m) => {
                self.label(path, &m.label);
                if m.items.is_empty() {
                    self.issue(path, "a menu needs at least one item");
                }
                for (i, item) in m.items.iter().enumerate() {
                    let p = format!("{path}.items[{i}]");
                    self.label(&p, &item.label);
                    self.action(&format!("{p}.action"), &item.action, form);
                }
            }
            Component::Progress(p) => {
                if p.max == 0 {
                    self.issue(path, "progress needs max ≥ 1");
                }
            }
            Component::Squares(s) => {
                self.label(path, &s.label);
                let most = match s.style {
                    SquaresStyle::Each => 20,
                    SquaresStyle::Days | SquaresStyle::Line => 100,
                    SquaresStyle::Share => u32::MAX,
                };
                if s.total == 0 || s.total > most || s.value.saturating_add(s.added) > most {
                    self.issue(path, format!("squares need a total from 1 to {most}"));
                }
            }
            Component::Stats(s) => {
                if s.items.is_empty() || s.items.len() > 3 {
                    self.issue(path, "stats need one to three items");
                }
                for (i, item) in s.items.iter().enumerate() {
                    self.label(&format!("{path}.items[{i}]"), &item.label);
                }
            }
            Component::DayChart(d) => {
                self.label(path, &d.label);
                if d.days.is_empty() || d.days.len() > 31 {
                    self.issue(path, "a day_chart needs 1 to 31 days");
                }
            }
            Component::Meter(m) => {
                self.label(path, &m.label);
                if m.max == 0 {
                    self.issue(path, "meter needs max ≥ 1");
                }
            }
            Component::Transcript(t) => {
                self.label(path, &t.label);
            }
            Component::Pictures(p) => {
                for (i, item) in p.items.iter().enumerate() {
                    let at = format!("{path}.items[{i}]");
                    self.label(&at, &item.title);
                    self.url(&format!("{at}.image"), &item.image, UrlUse::Media);
                    self.action(&format!("{at}.action"), &item.action, form);
                }
            }
            Component::Embed(e) => {
                if let Err(err) = check_route(&e.route) {
                    self.issue(&format!("{path}.route"), err);
                }
                self.core_only(&format!("{path}.fallback"), &e.fallback);
                self.component(&format!("{path}.fallback"), &e.fallback, form);
                return;
            }
            Component::Native(n) => {
                match &n.island {
                    Island::TilePreview(p) => {
                        self.colour(&format!("{path}.props.accent_color"), &p.accent_color);
                        if let Some(url) = &p.image_url {
                            self.url(&format!("{path}.props.image_url"), url, UrlUse::Media);
                        }
                    }
                    Island::ImageUpload(p) => {
                        if p.min > p.max || p.value.len() > p.max as usize || p.max == 0 {
                            self.issue(
                                path,
                                "image_upload needs 0 < max, min ≤ max and at most max values",
                            );
                        }
                    }
                    Island::ColourPicker(p) => {
                        if let Some(c) = &p.value {
                            self.colour(&format!("{path}.props.value"), c);
                        }
                    }
                    Island::SignIn(p) => {
                        if p.providers.is_empty() {
                            self.issue(path, "sign_in needs a provider");
                        }
                        if let Some(a) = &p.then {
                            self.action(&format!("{path}.props.then"), a, form);
                        }
                    }
                    Island::GridLocator(_) => {}
                    Island::Editor(p) => self.editor(&format!("{path}.props"), p),
                    Island::Audio(p) => {
                        // A file of the app's own API, never an address elsewhere: it is fetched with the person's token
                        if !p.src.starts_with("/v1/")
                            || p.src.contains("..")
                            || check_route(&p.src).is_err()
                        {
                            self.issue(
                                &format!("{path}.props.src"),
                                "audio needs a path under /v1/",
                            );
                        }
                    }
                }
                self.core_only(&format!("{path}.fallback"), &n.fallback);
                // A fallback replaces the island in place, so it is validated in the same context,
                // except that inputs inside it are not required (an island may stand in for a field).
                self.component(&format!("{path}.fallback"), &n.fallback, form);
                return;
            }
        }
        for (i, child) in c.children().into_iter().enumerate() {
            self.component(&format!("{path}.children[{i}]"), child, form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        components::{Choice, ChoiceOption, Stepper, TextField},
        islands::{ColourPickerProps, ImageUploadProps, Native},
    };

    fn policy() -> Policy {
        Policy {
            max_document_bytes: 100_000,
            insecure_media_hosts: vec!["localhost:9000".into()],
        }
    }

    #[test]
    fn urls_follow_the_allow_list() {
        let p = policy();
        assert!(check_url("https://example.org/x", UrlUse::External, &p).is_ok());
        assert!(check_url("mailto:a@example.org", UrlUse::External, &p).is_ok());
        assert!(check_url("tel:+34600000000", UrlUse::External, &p).is_ok());
        assert!(check_url("http://localhost:9000/b/x.webp", UrlUse::Media, &p).is_ok());
        for (url, used) in [
            ("http://example.org", UrlUse::External),
            ("javascript:alert(1)", UrlUse::External),
            ("JavaScript:alert(1)", UrlUse::Media),
            ("data:image/png;base64,AA", UrlUse::Media),
            ("mailto:a@example.org", UrlUse::Share),
            ("tel:123", UrlUse::Media),
            ("https://", UrlUse::External),
            ("https://user@evil.example", UrlUse::External),
            ("https://a b", UrlUse::External),
            ("http://localhost:9000/x", UrlUse::External),
            ("http://evil.example/x", UrlUse::Media),
            ("//example.org", UrlUse::External),
            ("", UrlUse::External),
        ] {
            assert!(check_url(url, used, &p).is_err(), "{url}");
        }
    }

    #[test]
    fn only_the_size_cap_is_advisory() {
        use crate::build::*;
        let tiny = Policy {
            max_document_bytes: 10,
            ..policy()
        };
        let big = Screen::root("big", "/big").body(ui![text("a long enough body")]);
        let err = big.validate(&tiny).unwrap_err();
        assert!(err.is_advisory_only(), "{err}");
        let bad_route = Screen::root("bad", "/big").body(ui![
            text("x"),
            button("Go", Action::navigate("//evil.example")),
        ]);
        let err = bad_route.validate(&tiny).unwrap_err();
        assert!(!err.is_advisory_only(), "{err}");
        assert!(err.issues.iter().any(|i| i.severity == Severity::Error));
    }

    #[test]
    fn routes_and_action_ids() {
        assert!(check_route("/tile/3/-4").is_ok());
        assert!(check_route("/listing/edit?rental=01").is_ok());
        for bad in ["tile", "//evil.example", "/a b", "", "/a\\b"] {
            assert!(check_route(bad).is_err(), "{bad}");
        }
        assert!(check_action_id("admin.voucher.create").is_ok());
        assert!(check_action_id("session.revoke_all").is_ok());
        for bad in [
            "",
            "Rental.create",
            "rental..create",
            "rental.",
            "rental-create",
        ] {
            assert!(check_action_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn patterns_must_be_simple_and_anchored() {
        assert!(check_pattern(r"^[A-Z0-9-]{4,32}$").is_ok());
        assert!(check_pattern(r"^(?:ab)+$").is_ok());
        for bad in [
            r"[a-z]+",
            r"^[a-z]+",
            r"[a-z]+$",
            r"^a\$",
            r"^(?i)a$",
            r"^(?=a)a$",
            r"^($",
        ] {
            assert!(check_pattern(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn text_rules_name_the_field_and_cap() {
        let rules = TextRules {
            required: true,
            min_len: Some(2),
            max_len: Some(5),
            pattern: Some(r"^[a-zñ]+$".into()),
            pattern_message: None,
        };
        assert_eq!(
            check_text(&rules, "Title", ""),
            Err("Title is required.".into())
        );
        assert_eq!(
            check_text(&rules, "What is it?", ""),
            Err("Please answer this one.".into())
        );
        assert_eq!(
            check_text(&rules, "Title", "a"),
            Err("Title must be at least 2 characters.".into())
        );
        assert_eq!(
            check_text(&rules, "Title", "abcdef"),
            Err("Title must be 5 characters or fewer.".into())
        );
        // Code points, not bytes: "ñññññ" is 5 characters, 10 bytes.
        assert_eq!(check_text(&rules, "Title", "ñññññ"), Ok(()));
        assert_eq!(
            check_text(&rules, "Title", "AB"),
            Err("Title is not in the expected format.".into())
        );
        let optional = TextRules {
            max_len: Some(3),
            ..TextRules::default()
        };
        assert_eq!(check_text(&optional, "Contact", ""), Ok(()));
    }

    fn form() -> Form {
        Form {
            id: "f".into(),
            submit: None,
            children: vec![
                Component::TextField(TextField {
                    name: "title".into(),
                    label: "Title".into(),
                    rules: TextRules {
                        required: true,
                        max_len: Some(5),
                        ..TextRules::default()
                    },
                    ..TextField::default()
                }),
                Component::Choice(Choice {
                    name: "days".into(),
                    label: "Duration".into(),
                    required: true,
                    options: vec![ChoiceOption {
                        value: "7".into(),
                        label: "7 days".into(),
                        ..ChoiceOption::default()
                    }],
                    ..Choice::default()
                }),
                Component::Stepper(Stepper {
                    name: "n".into(),
                    label: "Count".into(),
                    min: 1,
                    max: 9,
                    step: 2,
                    value: 1,
                    ..Stepper::default()
                }),
                Component::Native(Native {
                    id: None,
                    island: Island::ImageUpload(ImageUploadProps {
                        name: "image_ids".into(),
                        label: "Pictures".into(),
                        value: vec![],
                        min: 1,
                        max: 2,
                        min_crop_px: 256,
                        max_bytes: 1,
                        accepted_types: vec!["image/png".into()],
                    }),
                    fallback: Box::new(Component::Hidden(crate::components::Hidden {
                        id: None,
                        name: "image_ids".into(),
                        value: FormValue::List(vec![]),
                    })),
                }),
                Component::Native(Native {
                    id: None,
                    island: Island::ColourPicker(ColourPickerProps {
                        name: "accent_color".into(),
                        label: "Colour".into(),
                        value: None,
                        required: false,
                    }),
                    fallback: Box::new(Component::Spacer(Default::default())),
                }),
            ],
        }
    }

    #[test]
    fn progress_needs_a_positive_max_and_may_overflow() {
        use crate::build::*;
        let check = |p: crate::Progress| {
            crate::Screen::push("t", "/t")
                .body(ui![p])
                .validate(&crate::fixtures::policy())
        };
        assert!(check(progress(0, 1)).is_ok());
        assert!(check(progress(150, 100).ring()).is_ok(), "drawn as full");
        let issues = format!("{:?}", check(progress(0, 0)).unwrap_err());
        assert!(issues.contains("max ≥ 1"), "{issues}");
    }

    #[test]
    fn squares_and_stats_have_limits() {
        use crate::build::*;
        let ok = |c: Vec<Component>| {
            crate::Screen::push("t", "/t")
                .body(c)
                .validate(&crate::fixtures::policy())
                .is_ok()
        };
        assert!(ok(ui![squares("14 days left", 14, 30).added(60)]));
        assert!(!ok(ui![squares("", 14, 30)]), "needs words");
        assert!(!ok(ui![squares("none", 0, 0)]));
        assert!(!ok(ui![
            squares("3 of 21", 3, 21).style(crate::SquaresStyle::Each)
        ]));
        assert!(ok(ui![
            squares("62%", 6_200, 10_000).style(crate::SquaresStyle::Share)
        ]));
        assert!(!ok(ui![stats([])]));
        assert!(!ok(ui![stats((0..4).map(|n| stat(n, "tiles")))]));
        assert!(!ok(ui![day_chart("Tiles", [], "a", "b")]));
    }

    #[test]
    fn form_check_applies_every_input_rule() {
        let values: Params = [
            ("title".to_owned(), FormValue::from("abcdef")),
            ("days".to_owned(), FormValue::from("8")),
            ("n".to_owned(), FormValue::from(4)),
            (
                "image_ids".to_owned(),
                FormValue::List(vec!["a".into(), "b".into(), "c".into()]),
            ),
            ("accent_color".to_owned(), FormValue::from("red")),
        ]
        .into_iter()
        .collect();
        let errors = form().check(&values).unwrap_err();
        assert_eq!(errors["title"], "Title must be 5 characters or fewer.");
        assert_eq!(errors["days"], "Choose one of the options for Duration.");
        assert_eq!(errors["n"], "Count must be in steps of 2.");
        assert_eq!(errors["image_ids"], "Pictures can have up to 2 images.");
        assert_eq!(
            errors["accent_color"],
            "Colour must be a colour like #1A2B3C."
        );

        let empty = form().check(&Params::new()).unwrap_err();
        assert_eq!(empty["title"], "Title is required.");
        assert_eq!(empty["days"], "Duration is required.");
        assert_eq!(empty["image_ids"], "Pictures needs at least 1 image.");
        assert!(!empty.contains_key("n") && !empty.contains_key("accent_color"));

        let good: Params = [
            ("title".to_owned(), FormValue::from("abc")),
            ("days".to_owned(), FormValue::from("7")),
            ("n".to_owned(), FormValue::from(5)),
            ("image_ids".to_owned(), FormValue::List(vec!["a".into()])),
            ("accent_color".to_owned(), FormValue::from("#A1B2C3")),
        ]
        .into_iter()
        .collect();
        assert_eq!(form().check(&good), Ok(()));
        let wrong: Params = [("title".to_owned(), FormValue::from(3))]
            .into_iter()
            .collect();
        assert_eq!(
            form().check(&wrong).unwrap_err()["title"],
            "Title has the wrong type."
        );
        assert!(matches!(
            form().invalid_result(&wrong, "Fix it."),
            Some(ActionResult::Invalid { .. })
        ));
    }
}
