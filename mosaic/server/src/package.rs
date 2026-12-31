//! Packages: a mosaic app as one JSON file of BUI screens (mosaic/docs/apps.md, ADR-0050), and everything
//! that is checked before one is published. The rules are those of the device, so that what passes here
//! runs there; what the system offers is `mosaic/contracts/system.json`.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use bui::Policy;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    apps::{Build, Kind},
    config::AppLimits,
    template,
};

/// Icons are shown at this size at most.
const ICON_PX: u32 = 124;
/// The device keeps an id in 16 bytes, as a file name and as the name of its saved values.
const ID_MAX: usize = 15;
/// The system that runs `boot`. An older one would open the app without it.
const BOOT_API: u32 = 3;
/// The system that knows `$live` and the components that use it. An older one would leave them out.
const LIVE_API: u32 = 6;
/// Components of one screen that follow values.
const LIVE_MOST: usize = 4;
/// Where `$live` works: these are drawn again on their own.
const LIVE_PROPS: [(&str, &str); 3] = [
    ("meter", "value"),
    ("transcript", "lines"),
    ("transcript", "open"),
];
/// The capability that needs no permission.
const BASIC: &str = "basic";
/// What a part of a route is while a package is checked. `system.json` has an app of this name.
const ROUTE_SAMPLE: &str = "sample";

#[derive(Debug, Deserialize)]
struct Capability {
    /// Shown in the store.
    #[serde(default)]
    summary: String,
    /// For system apps only.
    #[serde(default)]
    system: bool,
    #[serde(default)]
    data: Map<String, Value>,
    #[serde(default)]
    calls: BTreeMap<String, Map<String, Value>>,
}

#[derive(Debug, Deserialize)]
struct Contract {
    api: u32,
    /// Paths for `$live`.
    live: Vec<String>,
    capabilities: BTreeMap<String, Capability>,
}

/// Compiled in and covered by a test, so it always parses.
#[allow(clippy::expect_used)]
static CONTRACT: LazyLock<Contract> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../contracts/system.json"))
        .expect("contracts/system.json")
});

/// What a permission means to a person, for the store.
pub fn permission_summary(permission: &str) -> Option<&'static str> {
    CONTRACT
        .capabilities
        .get(permission)
        .map(|c| c.summary.as_str())
        .filter(|s| !s.is_empty())
}

/// What an app needs before it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Requirement {
    /// The device is paired with a person.
    Account,
}

/// An `app.json`, and with its icon in it, a package.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub id: String,
    pub name: String,
    /// One or two sentences for the store.
    pub summary: String,
    /// Goes up with every release.
    pub version: i32,
    /// The system it was made for (`api` in `contracts/system.json`).
    pub api: u32,
    /// Capabilities it uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<Requirement>,
    /// The platform API that has the screens and actions which are not in the package, e.g.
    /// `/mosaic/api/v1/device/ui`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// A PNG in Base64. Not in `app.json`: it is the file `icon.png` next to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// What the app has saved before it saves anything: `data`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
    /// Lists of actions with placeholders, by name. `app.<name>` runs one, step by step.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub actions: BTreeMap<String, Vec<Value>>,
    /// What happens when the app opens (mosaic/docs/boot.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<Boot>,
    /// BUI screens with placeholders, by route. A part `:name` of a route matches anything.
    pub screens: BTreeMap<String, Value>,
}

/// Steps like those of `actions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boot {
    /// The first screen waits for these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sync: Vec<Value>,
    /// These run behind it.
    #[serde(default, rename = "async", skip_serializing_if = "Vec::is_empty")]
    pub background: Vec<Value>,
}

/// Why a package cannot be published: one line per problem.
#[derive(Debug, thiserror::Error)]
#[error("{}", .0.join("\n"))]
pub struct Refused(pub Vec<String>);

/// A package that passed, as it is stored and downloaded.
#[derive(Debug, Clone)]
pub struct Checked {
    pub package: Package,
    pub json: String,
    pub icon: Vec<u8>,
}

impl TryFrom<Checked> for Build {
    type Error = std::num::TryFromIntError;

    fn try_from(c: Checked) -> Result<Self, Self::Error> {
        Ok(Self {
            api: i32::try_from(c.package.api)?,
            id: c.package.id,
            version: c.package.version,
            kind: Kind::Json,
            name: c.package.name,
            summary: c.package.summary,
            permissions: c.package.permissions,
            package: c.json.into_bytes(),
            icon: c.icon,
        })
    }
}

/// Puts `icon.png` into an `app.json` and checks the result. `system` allows the capabilities that change
/// the device: only for the apps compiled into the server.
pub fn check(
    app_json: &str,
    icon: &[u8],
    system: bool,
    limits: &AppLimits,
) -> Result<Checked, Refused> {
    let mut package: Package =
        serde_json::from_str(app_json).map_err(|e| Refused(vec![format!("app.json: {e}")]))?;
    package.icon = Some(BASE64.encode(icon));
    let mut problems = Vec::new();
    check_manifest(&package, system, limits, &mut problems);
    check_icon(icon, limits, &mut problems);
    for (route, screen) in &package.screens {
        if depth(screen) > limits.depth {
            problems.push(format!(
                "screens {route:?}: nested deeper than {}",
                limits.depth
            ));
            continue;
        }
        check_screen(&package, route, screen, limits, &mut problems);
    }
    for (name, steps) in &package.actions {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            problems.push(format!("actions {name:?}: names use a-z and _"));
        }
        let what = format!("actions {name:?}");
        check_steps(&package, &what, steps, limits, &mut problems);
    }
    if let Some(boot) = &package.boot {
        if package.api < BOOT_API {
            problems.push(format!("boot: needs \"api\": {BOOT_API}"));
        }
        for (what, steps) in [("boot.sync", &boot.sync), ("boot.async", &boot.background)] {
            // There is no page yet that could go anywhere
            let only_calls =
                |step: &Value| step.get("type").and_then(Value::as_str) == Some("call");
            if !steps.iter().all(only_calls) {
                problems.push(format!("{what}: only \"call\" works here"));
            }
            check_steps(&package, what, steps, limits, &mut problems);
        }
    }
    let json = serde_json::to_string(&package).map_err(|e| Refused(vec![e.to_string()]))?;
    if json.len() > limits.package_bytes {
        problems.push(format!(
            "the package has {} bytes; at most {} are allowed",
            json.len(),
            limits.package_bytes
        ));
    }
    if problems.is_empty() {
        Ok(Checked {
            package,
            json,
            icon: icon.to_vec(),
        })
    } else {
        Err(Refused(problems))
    }
}

/// Levels of lists and objects. The device reads JSON recursively, on a small stack.
fn depth(node: &Value) -> usize {
    match node {
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        Value::Object(o) => 1 + o.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

pub fn id_is_valid(id: &str) -> bool {
    id.len() <= ID_MAX
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn check_manifest(p: &Package, system: bool, limits: &AppLimits, problems: &mut Vec<String>) {
    if !id_is_valid(&p.id) {
        problems.push(format!(
            "id: a-z, 0-9 and _, a letter first, at most {ID_MAX} characters"
        ));
    }
    for (what, text, max) in [
        ("name", &p.name, limits.name_bytes),
        ("summary", &p.summary, limits.summary_bytes),
    ] {
        if text.trim().is_empty() || text.len() > max {
            problems.push(format!("{what}: 1 to {max} bytes"));
        }
    }
    if p.version < 1 {
        problems.push("version: a whole number from 1".into());
    }
    if p.api < 1 || p.api > CONTRACT.api {
        problems.push(format!("api: 1 to {}", CONTRACT.api));
    }
    for name in &p.permissions {
        match CONTRACT.capabilities.get(name) {
            None => problems.push(format!("permissions: there is no {name:?}")),
            Some(_) if name == BASIC => problems.push("permissions: \"basic\" needs none".into()),
            Some(c) if c.system && !system => {
                problems.push(format!("permissions: {name:?} is for system apps"));
            }
            Some(_) => {}
        }
    }
    if let Some(server) = &p.server
        && !limits.servers.contains(server)
    {
        problems.push(format!(
            "server: {server:?} is not an API that apps may use"
        ));
    }
    if !p.screens.contains_key("/") && p.server.is_none() {
        problems.push("screens: \"/\" is missing".into());
    }
    if p.actions.len() > limits.actions {
        problems.push(format!("actions: at most {}", limits.actions));
    }
    let saved = serde_json::to_vec(&p.data).map_or(usize::MAX, |v| v.len());
    if saved > limits.data_bytes {
        problems.push(format!("data: at most {} bytes", limits.data_bytes));
    }
    if !p.data.is_empty() && !p.permissions.iter().any(|name| name == "storage") {
        problems.push("data: needs the permission \"storage\"".into());
    }
    if p.screens.len() > limits.screens {
        problems.push(format!("screens: at most {}", limits.screens));
    }
}

/// Only the header: the device's decoder is tolerant, but its memory is not.
pub(crate) fn check_icon(icon: &[u8], limits: &AppLimits, problems: &mut Vec<String>) {
    let size = |at: usize| {
        icon.get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
    };
    if !icon.starts_with(b"\x89PNG\r\n\x1a\n")
        || size(16) != Some(ICON_PX)
        || size(20) != Some(ICON_PX)
    {
        problems.push(format!(
            "icon.png: must be a PNG of {ICON_PX} x {ICON_PX} pixels"
        ));
    }
    if icon.len() > limits.icon_bytes {
        problems.push(format!("icon.png: at most {} bytes", limits.icon_bytes));
    }
}

/// Does a route such as `/apps/timer` match a pattern such as `/apps/:id`?
fn matches(pattern: &str, route: &str) -> bool {
    let path = route.split('?').next().unwrap_or_default();
    pattern.split('/').count() == path.split('/').count()
        && pattern.split('/').zip(path.split('/')).all(|(p, r)| {
            if p.starts_with(':') {
                !r.is_empty()
            } else {
                p == r
            }
        })
}

/// What a package's placeholders see here: the samples of its capabilities.
fn sample(p: &Package, pattern: &str) -> Value {
    let mut data = Map::new();
    let allowed = std::iter::once(BASIC).chain(p.permissions.iter().map(String::as_str));
    for capability in allowed.filter_map(|name| CONTRACT.capabilities.get(name)) {
        data.extend(capability.data.clone());
    }
    if let Some(Value::Object(saved)) = data.get_mut("data") {
        saved.extend(p.data.clone());
    }
    if let Some(Value::Object(history)) = data.get_mut("history") {
        let mut keys = BTreeSet::new();
        p.actions
            .values()
            .flatten()
            .chain(p.screens.values())
            .for_each(|node| find_history(node, &mut keys));
        for key in keys {
            let day = json!({ "name": "Today", "value": 1 });
            history.insert(key, json!({ "today": 1, "most": 1, "days": [day] }));
        }
    }
    let route: Map<String, Value> = pattern
        .split('/')
        .filter_map(|part| part.strip_prefix(':'))
        .map(|name| (name.to_owned(), json!(ROUTE_SAMPLE)))
        .collect();
    data.insert("route".into(), Value::Object(route));
    Value::Object(data)
}

/// What the app counts per day: the keys of its `system.history.add` calls.
fn find_history(node: &Value, keys: &mut BTreeSet<String>) {
    if node.get("action_id").and_then(Value::as_str) == Some("system.history.add")
        && let Some(key) = node.pointer("/params/key").and_then(Value::as_str)
    {
        keys.insert(key.to_owned());
    }
    match node {
        Value::Array(entries) => entries.iter().for_each(|e| find_history(e, keys)),
        Value::Object(o) => o.values().for_each(|v| find_history(v, keys)),
        _ => {}
    }
}

/// An action on its own: BUI's rules, then the device's.
fn check_action(p: &Package, action: &Value, limits: &AppLimits, problem: &mut impl FnMut(String)) {
    check_nodes(p, action, problem);
    // BUI checks whole documents
    let document = json!({
        "bui": "1.0", "id": "action", "route": "/", "presentation": "push",
        "body": [{ "type": "button", "label": "Key", "action": action }],
    });
    match serde_json::from_value::<bui::Screen>(document) {
        Err(e) => problem(format!("not a BUI action: {e}")),
        Ok(screen) => {
            if let Err(e) = screen.validate(&policy(limits)) {
                e.issues.into_iter().for_each(|i| problem(i.message));
            }
        }
    }
}

fn check_steps(
    p: &Package,
    what: &str,
    steps: &[Value],
    limits: &AppLimits,
    problems: &mut Vec<String>,
) {
    let mut problem = |text: String| problems.push(format!("{what}: {text}"));
    if steps.iter().map(depth).max() > Some(limits.depth) {
        return problem(format!("nested deeper than {}", limits.depth));
    }
    if steps.len() > limits.steps {
        problem(format!("at most {} steps", limits.steps));
    }
    let data = sample(p, "/");
    let steps = Value::Array(steps.to_vec());
    let mut unknown = BTreeSet::new();
    find_unknown_paths(&steps, &data, &mut unknown);
    for path in unknown {
        problem(format!(
            "nothing is called {path:?}, or a permission is missing"
        ));
    }
    let expanded = template::expand_everything(&steps, &data).unwrap_or_default();
    for step in expanded.as_array().into_iter().flatten() {
        check_action(p, step, limits, &mut problem);
    }
}

/// What the buttons on the case do while a screen is in front: `{"plus": {"click": <action>}}`.
fn check_keys(p: &Package, keys: &Value, limits: &AppLimits, problem: &mut impl FnMut(String)) {
    let Some(keys) = keys.as_object() else {
        return problem("keys: must be an object".into());
    };
    for (key, presses) in keys {
        let allowed: &[&str] = match key.as_str() {
            "plus" | "minus" => &["click", "hold"],
            // Holding it switches the device off
            "power" => &["click"],
            _ => &[],
        };
        let Some(presses) = presses.as_object().filter(|_| !allowed.is_empty()) else {
            problem(format!(
                "keys: {key:?} is not \"plus\", \"minus\" or \"power\" with an object"
            ));
            continue;
        };
        for (press, action) in presses {
            if allowed.contains(&press.as_str()) {
                check_action(p, action, limits, &mut |text| {
                    problem(format!("keys {key}.{press}: {text}"))
                });
            } else {
                problem(format!("keys: {key:?} has no {press:?}"));
            }
        }
    }
}

fn policy(limits: &AppLimits) -> Policy {
    Policy {
        max_document_bytes: limits.package_bytes,
        insecure_media_hosts: Vec::new(),
    }
}

fn check_screen(
    p: &Package,
    pattern: &str,
    screen: &Value,
    limits: &AppLimits,
    problems: &mut Vec<String>,
) {
    let mut problem = |text: String| problems.push(format!("screens {pattern:?}: {text}"));
    if let Err(e) = bui::validate::check_route(pattern) {
        return problem(e);
    }
    let data = sample(p, pattern);
    let mut unknown = BTreeSet::new();
    find_unknown_paths(screen, &data, &mut unknown);
    for path in unknown {
        problem(format!(
            "nothing is called {path:?}, or a permission is missing"
        ));
    }

    check_live(p, screen, &mut problem);
    if count_live(screen) > LIVE_MOST {
        problem(format!("at most {LIVE_MOST} components with $live"));
    }

    let Some(Value::Object(mut document)) = template::expand_everything(screen, &data) else {
        return problem("must be an object".into());
    };
    // The device knows these, so nobody has to write them
    for (key, value) in [
        ("bui", "1.0"),
        ("id", p.id.as_str()),
        ("route", pattern),
        ("presentation", "push"),
    ] {
        document.entry(key).or_insert_with(|| json!(value));
    }
    // The device's own, so BUI does not know it
    if let Some(keys) = document.remove("keys") {
        check_keys(p, &keys, limits, &mut problem);
    }
    let document = Value::Object(document);
    check_nodes(p, &document, &mut problem);
    match serde_json::from_value::<bui::Screen>(document) {
        Err(e) => problem(format!("not a BUI screen: {e}")),
        Ok(screen) => {
            if let Err(e) = screen.validate(&policy(limits)) {
                for issue in e.issues {
                    problem(format!("{}: {}", issue.path, issue.message));
                }
            }
        }
    }
}

/// Paths that no capability of the package offers. What is under `data` and `history` is the app's own, and `item`
/// depends on where it is used.
fn find_unknown_paths(node: &Value, data: &Value, unknown: &mut BTreeSet<String>) {
    let mut look_up = |path: &str| {
        let mut parts = path.split('.');
        let (first, rest) = path.split_once('.').unwrap_or((path, ""));
        let saved = matches!(first, "data" | "history") && !rest.is_empty();
        let known = parts.try_fold(data, |v, key| v.get(key)).is_some();
        let own = first == "item" || (saved && data.get(first).is_some());
        if !own && !known {
            unknown.insert(path.to_owned());
        }
    };
    match node {
        Value::String(s) => template::placeholders(s).into_iter().for_each(look_up),
        Value::Array(entries) => entries
            .iter()
            .for_each(|e| find_unknown_paths(e, data, unknown)),
        Value::Object(o) => {
            for (key, value) in o {
                if key.starts_with('$') {
                    match value.as_str() {
                        Some(path) => {
                            template::placeholders(path)
                                .into_iter()
                                .for_each(&mut look_up);
                            if !path.contains("{{item") {
                                let path = template::expand(value, data);
                                look_up(path.as_ref().and_then(Value::as_str).unwrap_or_default());
                            }
                        }
                        None => look_up(&format!("{key}: {value}")),
                    }
                }
            }
            for (key, value) in o {
                if !key.starts_with('$') {
                    find_unknown_paths(value, data, unknown);
                }
            }
        }
        _ => {}
    }
}

fn count_live(node: &Value) -> usize {
    match node {
        Value::Array(entries) => entries.iter().map(count_live).sum(),
        Value::Object(o) => {
            usize::from(o.values().any(|v| v.get("$live").is_some()))
                + o.values().map(count_live).sum::<usize>()
        }
        _ => 0,
    }
}

/// `$live` only where the device follows it, and only with values made for that.
fn check_live(p: &Package, node: &Value, problem: &mut impl FnMut(String)) {
    match node {
        Value::Array(entries) => entries.iter().for_each(|e| check_live(p, e, problem)),
        Value::Object(o) => {
            let kind = o.get("type").and_then(Value::as_str).unwrap_or_default();
            if matches!(kind, "meter" | "transcript") && p.api < LIVE_API {
                problem(format!("{kind:?} needs \"api\": {LIVE_API}"));
            }
            for (key, value) in o {
                match value.get("$live") {
                    Some(path) => {
                        if !LIVE_PROPS.contains(&(kind, key.as_str())) {
                            problem(format!("$live does not work for {key:?} of {kind:?}"));
                        }
                        if !CONTRACT.live.iter().any(|l| path == l) {
                            problem(format!("{path} is not a value for $live"));
                        }
                    }
                    None => check_live(p, value, problem),
                }
            }
        }
        _ => {}
    }
}

/// Actions the device can run for this package, and components it can draw.
fn check_nodes(p: &Package, node: &Value, problem: &mut impl FnMut(String)) {
    let text = |key: &str| node.get(key).and_then(Value::as_str).unwrap_or_default();
    match text("type") {
        "call" | "submit" => {
            let id = text("action_id");
            let given = node
                .get("params")
                .or_else(|| node.get("extra"))
                .and_then(Value::as_object);
            if id.starts_with("system.") {
                check_call(p, id, given, problem);
            } else if let Some(name) = id.strip_prefix("app.") {
                if !p.actions.contains_key(name) {
                    problem(format!("the app has no action {id:?}"));
                }
            } else if p.server.is_none() {
                problem(format!("{id:?} needs a \"server\""));
            }
        }
        "navigate" => {
            let route = text("route");
            if p.server.is_none() && !p.screens.keys().any(|pattern| matches(pattern, route)) {
                problem(format!("there is no screen {route:?}"));
            }
        }
        kind @ ("open_url" | "share" | "copy" | "grid_focus" | "sign_in" | "sign_out" | "print"
        | "native" | "embed" | "text_field" | "text_area") => {
            problem(format!("{kind:?} does nothing on the device"))
        }
        _ => {}
    }
    match node {
        Value::Array(entries) => entries.iter().for_each(|e| check_nodes(p, e, problem)),
        Value::Object(o) => o.values().for_each(|v| check_nodes(p, v, problem)),
        _ => {}
    }
}

fn check_call(
    p: &Package,
    id: &str,
    given: Option<&Map<String, Value>>,
    problem: &mut impl FnMut(String),
) {
    let found = CONTRACT
        .capabilities
        .iter()
        .find_map(|(name, c)| Some((name, c.calls.get(id)?)));
    let Some((capability, parameters)) = found else {
        return problem(format!("the system has no {id:?}"));
    };
    if capability != BASIC && !p.permissions.contains(capability) {
        problem(format!("{id:?} needs the permission {capability:?}"));
    }
    for (name, value) in given.into_iter().flatten() {
        let fits = match parameters.get(name).or_else(|| parameters.get("*")) {
            None => false,
            Some(Value::Array(values)) => values.contains(value),
            Some(Value::String(kind)) => match kind.as_str() {
                "text" => value.is_string(),
                // A part of a route is text, and the device reads the number in it
                "integer" => value.is_i64() || value == ROUTE_SAMPLE,
                "action" => value
                    .as_str()
                    .and_then(|v| v.strip_prefix("app."))
                    .is_some_and(|name| p.actions.contains_key(name)),
                "boolean" => value.is_boolean(),
                _ => value.is_string() || value.is_i64() || value.is_boolean(),
            },
            Some(_) => false,
        };
        if !fits {
            problem(format!("{id:?} does not take {name:?}: {value}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{builtin, config::Config};

    fn limits() -> AppLimits {
        Config::defaults().unwrap().limits.apps
    }

    fn problems(change: impl FnOnce(&mut Value)) -> String {
        let mut app = json!({
            "id": "demo", "name": "Demo", "summary": "A demo.", "version": 1, "api": 1,
            "permissions": ["sound"],
            "screens": { "/": { "title": "Demo", "body": [
                { "type": "button", "label": "Ring", "action":
                    { "type": "call", "action_id": "system.sound.play", "params": { "sound": "up" } } } ] } },
        });
        change(&mut app);
        match check(&app.to_string(), builtin::ALL[0].icon, false, &limits()) {
            Ok(_) => String::new(),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn our_own_apps_pass() {
        for app in builtin::ALL {
            let checked =
                check(app.json, app.icon, app.system, &limits()).unwrap_or_else(|e| panic!("{e}"));
            let again: Package = serde_json::from_str(&checked.json).unwrap();
            assert!(again.icon.is_some());
        }
    }

    #[test]
    fn a_package_cannot_do_more_than_it_says() {
        assert_eq!(problems(|_| {}), "");
        type Case = (&'static str, fn(&mut Value));
        let cases: [Case; 21] = [
            ("boot: needs \"api\": 3", |a| {
                a["boot"] = json!({ "sync": [] })
            }),
            ("boot.sync: only \"call\"", |a| {
                a["boot"] = json!({ "sync": [{ "type": "navigate", "route": "/" }] });
            }),
            (
                "boot.async: \"system.timer.stop\" needs the permission",
                |a| {
                    a["boot"] =
                        json!({ "async": [{ "type": "call", "action_id": "system.timer.stop" }] });
                },
            ),
            ("the app has no action \"app.go\"", |a| {
                a["screens"]["/"]["body"][0]["action"]["action_id"] = json!("app.go");
            }),
            (
                "actions \"go\": \"system.timer.stop\" needs the permission",
                |a| {
                    a["actions"] =
                        json!({ "go": [{ "type": "call", "action_id": "system.timer.stop" }] });
                },
            ),
            ("not a BUI action", |a| {
                a["actions"] = json!({ "go": [{ "type": "call" }] })
            }),
            ("keys plus.click: there is no screen", |a| {
                a["screens"]["/"]["keys"] =
                    json!({ "plus": { "click": { "type": "navigate", "route": "/x" } } });
            }),
            ("\"power\" has no \"hold\"", |a| {
                a["screens"]["/"]["keys"] = json!({ "power": { "hold": { "type": "dismiss" } } });
            }),
            ("\"volume\" is not", |a| {
                a["screens"]["/"]["keys"] = json!({ "volume": { "click": { "type": "dismiss" } } });
            }),
            ("data: needs the permission", |a| {
                a["data"] = json!({ "n": 1 })
            }),
            ("needs the permission \"sound\"", |a| {
                a["permissions"] = json!([])
            }),
            ("is for system apps", |a| {
                a["permissions"] = json!(["sound", "apps"])
            }),
            ("there is no \"imu\"", |a| {
                a["permissions"] = json!(["sound", "imu"])
            }),
            ("nothing is called \"wifi.networks\"", |a| {
                a["screens"]["/"]["title"] = json!("{{wifi.networks}}")
            }),
            ("nothing is called \"data.count\"", |a| {
                a["screens"]["/"]["title"] = json!("{{data.count}}")
            }),
            ("nothing is called \"apps.all\"", |a| {
                a["screens"]["/"]["body"][0]["$each"] = json!("apps.all");
            }),
            ("the system has no", |a| {
                a["screens"]["/"]["body"][0]["action"]["action_id"] = json!("system.sound.record");
            }),
            ("does not take \"sound\"", |a| {
                a["screens"]["/"]["body"][0]["action"]["params"]["sound"] = json!("loud");
            }),
            ("needs a \"server\"", |a| {
                a["screens"]["/"]["body"][0]["action"]["action_id"] = json!("orders.pay");
            }),
            ("is not an API", |a| {
                a["server"] = json!("https://example.com")
            }),
            ("there is no screen", |a| {
                a["screens"]["/"]["body"][0]["action"] =
                    json!({ "type": "navigate", "route": "/nowhere" });
            }),
        ];
        for (expected, change) in cases {
            let found = problems(change);
            assert!(
                found.contains(expected),
                "expected {expected:?}, got {found:?}"
            );
        }
    }

    /// `box.h` is what apps in C can use, and the contract lists all of it.
    #[test]
    fn the_contract_lists_everything_in_box_h() {
        let header = include_str!("../../device/components/box/include/box.h");
        let code: String = header
            .lines()
            .map(|line| line.split("//").next().unwrap_or_default().to_owned() + "\n")
            .collect();
        let words = |text: &str| -> Vec<String> {
            text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .map(str::to_owned)
                .collect()
        };
        let functions: BTreeSet<String> = code
            .match_indices('(')
            .filter(|(at, _)| !code[..*at].ends_with(' '))
            .filter_map(|(at, _)| words(&code[..at]).pop())
            .filter(|name| name.starts_with("box_") || name == "app_main")
            .collect();
        let events: BTreeSet<String> = words(&code)
            .into_iter()
            .filter_map(|word| word.strip_prefix("BOX_EVENT_").map(str::to_owned))
            .collect();

        let contract: Value =
            serde_json::from_str(include_str!("../../contracts/system.json")).unwrap();
        let listed = |what: &str| -> BTreeSet<String> {
            let parts = contract["c"].as_object().unwrap().values();
            parts
                .filter_map(|part| part.get(what)?.as_array())
                .flatten()
                .map(|name| name.as_str().unwrap().to_owned())
                .collect()
        };
        assert!(functions.len() > 40 && events.len() > 10);
        assert_eq!(listed("functions"), functions);
        assert_eq!(listed("events"), events);
    }

    #[test]
    fn values_of_sensors_need_their_permission() {
        let title = |a: &mut Value| {
            a["screens"]["/"]["title"] = json!("{{motion.up}} {{microphone.level}}")
        };
        assert!(problems(title).contains("\"motion.up\""));
        let allowed = problems(|a| {
            title(a);
            a["api"] = json!(4);
            a["permissions"] = json!(["sound", "motion", "microphone"]);
        });
        assert_eq!(allowed, "");
    }

    #[test]
    fn actions_keys_and_history_pass() {
        let found = problems(|a| {
            a["permissions"] = json!(["storage", "timer"]);
            a["api"] = json!(3);
            a["boot"] = json!({ "sync": [{ "$if": "timer.active", "type": "call", "action_id": "app.start" }], "async": [] });
            a["data"] = json!({ "minutes": 25, "rest": false });
            let app = |name: &str| json!({ "type": "call", "action_id": name });
            a["actions"] = json!({
                "start": [{ "$unless": "data.rest", "type": "call", "action_id": "system.timer.start",
                    "params": { "minutes": { "$value": "data.minutes" }, "done": "app.finished" } }],
                "finished": [
                    { "type": "call", "action_id": "system.history.add", "params": { "key": "focus", "by": 25 } },
                    app("app.start"),
                ],
            });
            a["screens"] = json!({
                "/": {
                    "body": [{ "$each": "history.focus.days", "type": "row", "title": "{{item.name}}" }],
                    "keys": { "plus": { "click": app("app.start"), "hold": app("system.timer.stop") },
                              "power": { "click": { "type": "navigate", "route": "/start/5" } } },
                },
                "/start/:minutes": { "body": [{ "type": "button", "label": "Start", "action":
                    { "type": "call", "action_id": "system.timer.start",
                      "params": { "minutes": "{{route.minutes}}" } } }] },
            });
        });
        assert_eq!(found, "");
    }

    /// What is only shown sometimes is checked all the same.
    #[test]
    fn conditions_hide_nothing_from_the_check() {
        let found = problems(|a| {
            a["screens"]["/"]["body"][0]["$unless"] = json!("clock.set");
            a["screens"]["/"]["body"][0]["action"]["action_id"] = json!("system.apps.remove");
        });
        assert!(found.contains("needs the permission \"apps\""), "{found}");
    }

    #[test]
    fn deep_nesting_is_refused() {
        let deep = |levels| {
            problems(|a| {
                a["screens"]["/"]["extra"] = (0..levels).fold(json!(1), |inner, _| json!([inner]));
            })
        };
        assert_eq!(deep(20), "");
        assert!(deep(60).contains("nested deeper"));
    }

    #[test]
    fn live_values_only_where_they_are_followed() {
        let live = |kind: &str, key: &str, path: &str| json!({ "type": kind, "label": "x", key: { "$live": path } });
        let with = |node: Value, api: u32| {
            problems(|a| {
                a["api"] = json!(api);
                a["permissions"] = json!(["listen"]);
                a["screens"]["/"]["body"] = json!([node]);
            })
        };
        assert_eq!(with(live("meter", "value", "listen.level"), 6), "");
        let many = vec![live("meter", "value", "listen.level"); 5];
        let row = json!({ "type": "vstack", "children": many });
        assert!(with(row, 6).contains("at most 4"));
        assert_eq!(with(live("transcript", "lines", "listen.lines"), 6), "");
        assert!(with(live("meter", "value", "listen.level"), 5).contains("\"api\": 6"));
        assert!(with(live("meter", "label", "listen.open"), 6).contains("does not work"));
        assert!(
            with(live("meter", "value", "battery.percent"), 6).contains("not a value for $live")
        );
    }

    #[test]
    fn routes_match_their_patterns() {
        assert!(matches("/", "/") && matches("/apps/:id", "/apps/timer?x=1"));
        assert!(
            !matches("/apps/:id", "/apps")
                && !matches("/apps/:id", "/apps/")
                && !matches("/a", "/b")
        );
    }
}
