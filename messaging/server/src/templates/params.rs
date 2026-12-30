//! Typed parameters of a message template (messaging/docs/messaging.md §2). Parameters are data, never markup:
//! a value never becomes Markdown or HTML ([`crate::render`] escapes it for where it lands).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value as Json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

use crate::config::MessagingLimits;

/// Longest `url` value.
pub const URL_MAX_CHARS: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    /// One line of text.
    Text,
    Integer,
    /// RFC 3339; shown in the person's time zone when known, else UTC, en-GB.
    Datetime,
    /// `https://` on `public_origin`'s host or one of `allow_hosts`; only ever a link target.
    Url,
    /// A user id; shown as that person's display name.
    User,
    /// An integer amount of coins: "12 coins".
    Coins,
}

impl ParamType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Integer => "integer",
            Self::Datetime => "datetime",
            Self::Url => "url",
            Self::User => "user",
            Self::Coins => "coins",
        }
    }
}

fn yes() -> bool {
    true
}

/// One parameter as the template file declares it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ParamType,
    #[serde(default = "yes")]
    pub required: bool,
    /// `text`: at most this many characters (≤ `limits.messaging.param_text_chars`, its default).
    #[serde(default)]
    pub max_len: Option<usize>,
    /// `text`: line breaks stay (a person's own words); otherwise a value is one line. Such a value fills Markdown
    /// fields only: in a line field its breaks become spaces.
    #[serde(default)]
    pub lines: bool,
    /// `integer`, `coins`.
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    /// `url`: other hosts allowed besides `public_origin`'s.
    #[serde(default)]
    pub allow_hosts: Vec<String>,
}

/// A checked parameter value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Integer(i64),
    Datetime(OffsetDateTime),
    Url(String),
    User(Uuid),
    Coins(i64),
}

/// Checked parameters by name (absent optional ones are missing).
pub type Values = BTreeMap<String, Value>;

impl Param {
    /// Checks the declaration against the limits; a sentence otherwise.
    pub fn check_definition(&self, limits: &MessagingLimits) -> Result<(), String> {
        if !crate::config::is_word(&self.name) {
            return Err(format!(
                "parameter name {:?} must be lower-case letters, digits and _",
                self.name
            ));
        }
        let only = |ok: bool, what: &str| {
            if ok {
                Ok(())
            } else {
                Err(format!(
                    "parameter {}: {what} does not apply to {}",
                    self.name,
                    self.kind.as_str()
                ))
            }
        };
        only(
            self.max_len.is_none() || self.kind == ParamType::Text,
            "max_len",
        )?;
        only(!self.lines || self.kind == ParamType::Text, "lines")?;
        let numeric = matches!(self.kind, ParamType::Integer | ParamType::Coins);
        only(self.min.is_none() || numeric, "min")?;
        only(self.max.is_none() || numeric, "max")?;
        only(
            self.allow_hosts.is_empty() || self.kind == ParamType::Url,
            "allow_hosts",
        )?;
        if let Some(n) = self.max_len
            && (n == 0 || n > limits.param_text_chars)
        {
            return Err(format!(
                "parameter {}: max_len must be 1 to {}",
                self.name, limits.param_text_chars
            ));
        }
        if let (Some(lo), Some(hi)) = (self.min, self.max)
            && lo > hi
        {
            return Err(format!("parameter {}: min is above max", self.name));
        }
        if self
            .allow_hosts
            .iter()
            .any(|h| h.is_empty() || h.contains(['/', ':', ' ']))
        {
            return Err(format!(
                "parameter {}: allow_hosts are bare host names",
                self.name
            ));
        }
        Ok(())
    }

    /// Ways `new` accepts less than `self` (empty: the same or more).
    pub fn tightened_by(&self, new: &Self) -> Vec<String> {
        let mut out = Vec::new();
        if self.kind != new.kind {
            out.push(format!(
                "type {} became {}",
                self.kind.as_str(),
                new.kind.as_str()
            ));
            return out;
        }
        if !self.required && new.required {
            out.push("it became required".into());
        }
        if new.max_len.unwrap_or(usize::MAX) < self.max_len.unwrap_or(usize::MAX) {
            out.push("max_len is lower".into());
        }
        if new.min.unwrap_or(i64::MIN) > self.min.unwrap_or(i64::MIN) {
            out.push("min is higher".into());
        }
        if new.max.unwrap_or(i64::MAX) < self.max.unwrap_or(i64::MAX) {
            out.push("max is lower".into());
        }
        if self
            .allow_hosts
            .iter()
            .any(|h| !new.allow_hosts.contains(h))
        {
            out.push("a host was removed from allow_hosts".into());
        }
        out
    }

    fn check_value(&self, v: &Json, public_host: &str) -> Result<Value, String> {
        let n = &self.name;
        match self.kind {
            ParamType::Text => {
                let s = v.as_str().ok_or_else(|| format!("{n} must be text."))?;
                if s.chars()
                    .any(|c| c.is_control() && !(self.lines && c == '\n'))
                {
                    return Err(format!("{n} must be one line of text."));
                }
                if self.required && s.trim().is_empty() {
                    return Err(format!("{n} is empty."));
                }
                if let Some(max) = self.max_len
                    && s.chars().count() > max
                {
                    return Err(format!("{n} is longer than {max} characters."));
                }
                Ok(Value::Text(s.to_owned()))
            }
            ParamType::Integer | ParamType::Coins => {
                let i = v
                    .as_i64()
                    .ok_or_else(|| format!("{n} must be a whole number."))?;
                if let Some(lo) = self.min
                    && i < lo
                {
                    return Err(format!("{n} must be at least {lo}."));
                }
                if let Some(hi) = self.max
                    && i > hi
                {
                    return Err(format!("{n} must be at most {hi}."));
                }
                Ok(if self.kind == ParamType::Coins {
                    Value::Coins(i)
                } else {
                    Value::Integer(i)
                })
            }
            ParamType::Datetime => v
                .as_str()
                .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
                .map(Value::Datetime)
                .ok_or_else(|| format!("{n} must be an RFC 3339 time.")),
            ParamType::Url => {
                let s = v.as_str().ok_or_else(|| format!("{n} must be a URL."))?;
                let rest = s
                    .strip_prefix("https://")
                    .ok_or_else(|| format!("{n} must start with https://."))?;
                let host = rest.split(['/', '?', '#']).next().unwrap_or("");
                let host_ok = !host.is_empty()
                    && (host.eq_ignore_ascii_case(public_host)
                        || self
                            .allow_hosts
                            .iter()
                            .any(|h| h.eq_ignore_ascii_case(host)));
                if !host_ok {
                    return Err(format!("{n} must be a link to {public_host}."));
                }
                // Kept out so a value can never end a Markdown link or an HTML attribute.
                if s.chars().count() > URL_MAX_CHARS
                    || s.chars()
                        .any(|c| c.is_whitespace() || c.is_control() || "()<>\"'\\`".contains(c))
                {
                    return Err(format!("{n} is not a valid URL."));
                }
                Ok(Value::Url(s.to_owned()))
            }
            ParamType::User => v
                .as_str()
                .and_then(|s| s.parse().ok())
                .map(Value::User)
                .ok_or_else(|| format!("{n} must be a user id.")),
        }
    }
}

/// Checks `given` against `params`: every required one present, none unknown, each valid. (Loading a
/// template gives every `text` parameter a `max_len`.)
pub fn check(
    params: &[Param],
    given: &Map<String, Json>,
    public_host: &str,
) -> Result<Values, Vec<String>> {
    let mut problems = Vec::new();
    for name in given.keys() {
        if !params.iter().any(|p| &p.name == name) {
            problems.push(format!("{name} is not a parameter of this template."));
        }
    }
    let mut values = Values::new();
    for p in params {
        match given.get(&p.name) {
            None | Some(Json::Null) => {
                if p.required {
                    problems.push(format!("{} is required.", p.name));
                }
            }
            Some(v) => match p.check_value(v, public_host) {
                Ok(v) => {
                    values.insert(p.name.clone(), v);
                }
                Err(e) => problems.push(e),
            },
        }
    }
    if problems.is_empty() {
        Ok(values)
    } else {
        Err(problems)
    }
}

/// `1,234` (en-GB grouping).
pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// `Tue 22 Dec, 18:00 UTC`: en-GB, in UTC until people have a time zone (messaging/docs/messaging.md §16).
pub fn datetime(t: OffsetDateTime) -> String {
    let fmt = time::macros::format_description!(
        "[weekday repr:short] [day padding:none] [month repr:short], [hour]:[minute]"
    );
    t.to_offset(time::UtcOffset::UTC)
        .format(&fmt)
        .map(|s| format!("{s} UTC"))
        .unwrap_or_default()
}

/// The visible text of a value. `names` holds display names of `user` values (missing: "Someone").
pub fn display(v: &Value, names: &BTreeMap<Uuid, String>) -> String {
    match v {
        Value::Text(s) | Value::Url(s) => s.clone(),
        Value::Integer(i) => grouped(*i),
        Value::Coins(1) => "1 coin".to_owned(),
        Value::Coins(c) => format!("{} coins", grouped(*c)),
        Value::Datetime(t) => datetime(*t),
        Value::User(id) => names
            .get(id)
            .filter(|n| !n.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "Someone".to_owned()),
    }
}

/// The user ids among `values` (their names are looked up before rendering).
pub fn users(values: &Values) -> Vec<Uuid> {
    values
        .values()
        .filter_map(|v| match v {
            Value::User(id) => Some(*id),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(toml: &str) -> Param {
        toml::from_str(toml).unwrap()
    }

    fn map(v: Json) -> Map<String, Json> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn values_are_checked_by_type_and_rule() {
        let params = vec![
            p("name = \"x\"\ntype = \"integer\"\nmin = 0"),
            p("name = \"t\"\ntype = \"text\"\nmax_len = 5\nrequired = false"),
            p("name = \"u\"\ntype = \"url\"\nallow_hosts = [\"cdn.test\"]"),
            p("name = \"at\"\ntype = \"datetime\""),
            p("name = \"who\"\ntype = \"user\""),
            p("name = \"c\"\ntype = \"coins\""),
        ];
        let ok = json!({"x": 1234, "u": "https://baldosa.app/a?b=1", "at": "2026-12-22T18:00:00Z",
            "who": "01930000-0000-7000-8000-000000000001", "c": 1});
        let v = check(&params, &map(ok), "baldosa.app").unwrap();
        assert_eq!(display(&v["x"], &BTreeMap::new()), "1,234");
        assert_eq!(display(&v["at"], &BTreeMap::new()), "Tue 22 Dec, 18:00 UTC");
        assert_eq!(display(&v["c"], &BTreeMap::new()), "1 coin");
        assert_eq!(display(&v["who"], &BTreeMap::new()), "Someone");
        assert!(!v.contains_key("t"));
        let bad = json!({"x": -1, "t": "toolong", "u": "https://evil.test/", "at": "tomorrow",
            "who": "ana", "c": "1", "extra": 1});
        let problems = check(&params, &map(bad), "baldosa.app").unwrap_err();
        assert_eq!(problems.len(), 7, "{problems:?}");
        for url in [
            "http://baldosa.app/",
            "https://baldosa.app/a b",
            "https://baldosa.app/a)",
            "https://baldosa.app.evil.test/",
        ] {
            let given = map(json!({"x": 1, "u": url, "at": "2026-12-22T18:00:00Z",
                "who": "01930000-0000-7000-8000-000000000001", "c": 1}));
            assert!(check(&params, &given, "baldosa.app").is_err(), "{url}");
        }
        let cdn = map(
            json!({"x": 1, "u": "https://cdn.test/x.png", "at": "2026-12-22T18:00:00Z",
            "who": "01930000-0000-7000-8000-000000000001", "c": 1}),
        );
        assert!(check(&params, &cdn, "baldosa.app").is_ok());
        let line = map(
            json!({"x": 1, "t": "a\nb", "u": "https://baldosa.app/", "at": "2026-12-22T18:00:00Z",
            "who": "01930000-0000-7000-8000-000000000001", "c": 1}),
        );
        assert!(check(&params, &line, "baldosa.app").is_err());
    }

    #[test]
    fn grouping() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(-1234567), "-1,234,567");
    }
}
