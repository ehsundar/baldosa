//! Placeholders in packages (mosaic/docs/apps.md §3): `{{path}}`, `$value`, `$live`, `$each`, `$if`, `$unless`. The device fills
//! them in before it draws a screen; the server does the same with sample values to check a package. Both
//! sides pass `mosaic/contracts/template.json`. Values are looked up, never computed.

use serde_json::{Map, Value};

/// What placeholders can see: the data, and `item` inside `$each`.
#[derive(Clone, Copy)]
struct Scope<'a> {
    data: &'a Value,
    item: Option<&'a Value>,
    /// Treat every condition as met, so that a check sees every part of a screen.
    everything: bool,
}

/// `template` with its placeholders filled in from `data`; `None` if its own condition leaves it out.
pub fn expand(template: &Value, data: &Value) -> Option<Value> {
    let scope = Scope {
        data,
        item: None,
        everything: false,
    };
    scope.expand(template)
}

/// Like [`expand`], with every `$if` and `$unless` met.
pub fn expand_everything(template: &Value, data: &Value) -> Option<Value> {
    let scope = Scope {
        data,
        item: None,
        everything: true,
    };
    scope.expand(template)
}

fn is_path(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The next placeholder of `s`: where it starts and ends, and its path.
fn next_placeholder(s: &str) -> Option<(usize, usize, &str)> {
    let mut from = 0;
    while let Some(open) = s[from..].find("{{").map(|i| from + i) {
        let close = open + s[open..].find("}}")?;
        let path = s[open + 2..close].trim_matches(' ');
        if is_path(path) {
            return Some((open, close + 2, path));
        }
        from = open + 2;
    }
    None
}

/// Every path a text looks up (`$each` and conditions are paths themselves, see [`crate::package`]).
pub fn placeholders(s: &str) -> Vec<&str> {
    let (mut rest, mut found) = (s, Vec::new());
    while let Some((_, end, path)) = next_placeholder(rest) {
        found.push(path);
        rest = &rest[end..];
    }
    found
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

impl<'a> Scope<'a> {
    fn look_up(&self, path: &str) -> Option<&'a Value> {
        let mut parts = path.split('.');
        let first = parts.next()?;
        let start = match self.item {
            Some(item) if first == "item" => item,
            _ => self.data.get(first)?,
        };
        parts.try_fold(start, |v, key| v.get(key))
    }

    fn text(&self, s: &str) -> String {
        let (mut rest, mut out) = (s, String::new());
        while let Some((start, end, path)) = next_placeholder(rest) {
            out.push_str(&rest[..start]);
            match self.look_up(path) {
                Some(Value::String(v)) => out.push_str(v),
                Some(v @ (Value::Number(_) | Value::Bool(_))) => out.push_str(&v.to_string()),
                _ => {}
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        out
    }

    /// The value at the path in `node[key]`, which may itself hold placeholders.
    fn refer(&self, node: &Map<String, Value>, key: &str) -> Option<&'a Value> {
        let path = self.text(node.get(key)?.as_str()?);
        self.look_up(&path)
    }

    fn kept(&self, node: &Map<String, Value>) -> bool {
        self.everything
            || ((!node.contains_key("$if") || truthy(self.refer(node, "$if")))
                && (!node.contains_key("$unless") || !truthy(self.refer(node, "$unless"))))
    }

    fn expand(&self, node: &Value) -> Option<Value> {
        match node {
            Value::Null => None,
            Value::String(s) => Some(Value::String(self.text(s))),
            Value::Array(entries) => Some(Value::Array(self.expand_list(entries))),
            // Looked up by the device while it draws. A check sees the sample instead, like any value.
            Value::Object(o) if o.contains_key("$live") && self.everything => {
                self.refer(o, "$live").cloned()
            }
            Value::Object(o) if o.contains_key("$live") => {
                let path = self.text(o.get("$live")?.as_str()?);
                self.kept(o)
                    .then(|| Value::Object(Map::from_iter([("$live".to_owned(), path.into())])))
            }
            Value::Object(o) if o.contains_key("$value") => self
                .refer(o, "$value")
                .filter(|v| !v.is_null() && self.kept(o))
                .cloned(),
            Value::Object(o) => self.kept(o).then(|| {
                o.iter()
                    .filter(|(k, _)| !k.starts_with('$'))
                    .filter_map(|(k, v)| Some((k.clone(), self.expand(v)?)))
                    .collect()
            }),
            other => Some(other.clone()),
        }
    }

    fn expand_list(&self, entries: &[Value]) -> Vec<Value> {
        let mut out = Vec::new();
        for entry in entries {
            let Some(o) = entry.as_object().filter(|o| o.contains_key("$each")) else {
                out.extend(self.expand(entry));
                continue;
            };
            let found = self.refer(o, "$each");
            let items = match found {
                Some(Value::Array(items)) => items.as_slice(),
                Some(one @ Value::Object(_)) => std::slice::from_ref(one),
                _ => &[],
            };
            for item in items {
                let inner = Scope {
                    item: Some(item),
                    ..*self
                };
                out.extend(inner.expand(entry));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_the_shared_cases() {
        let contract: Value =
            serde_json::from_str(include_str!("../../contracts/template.json")).unwrap();
        for case in contract["cases"].as_array().unwrap() {
            let got = expand(&case["template"], &contract["data"]);
            assert_eq!(got.as_ref(), Some(&case["result"]), "{}", case["name"]);
        }
    }
}
