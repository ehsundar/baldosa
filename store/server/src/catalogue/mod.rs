//! The catalogue (store/docs/store.md §3): plans, products and their immutable revisions.
//!
//! [`validate`] checks the product JSON an admin pastes (§3.1) and resolves it: known currencies only,
//! the coin price derived from `"coin": "auto[:<currency>]"`, every grant's type declared (by the store
//! for `wallet.*`, otherwise by the app named by its prefix) and its `params` valid against the JSON
//! Schema the app declared. Schemas are checked with the `jsonschema` crate (a small, maintained
//! validator for drafts 4 to 2020-12), so apps may use any keyword they like. Errors name the field:
//! `grants[0].params.days: 0 is less than the minimum of 1`.
//!
//! [`repo`] stores revisions (after asking each app to describe its grants) and reads the catalogue.

pub mod apply;
pub mod repo;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    config::Config,
    currency::{self, COIN, Factor},
    subscribers::{Grant, Registry, WALLET_COINS},
};

/// A field and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for FieldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

fn err(path: impl Into<String>, message: impl Into<String>) -> FieldError {
    FieldError {
        path: path.into(),
        message: message.into(),
    }
}

/// One price: `amount` minor units of `currency` (or coins).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub currency: String,
    pub amount: i64,
}

/// A product JSON, checked and resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Validated {
    pub sku: String,
    pub plan: String,
    pub name: String,
    pub description: String,
    /// In the admin's order; `coin` resolved.
    pub prices: Vec<Price>,
    pub grants: Vec<Grant>,
    pub max_per_user: Option<i32>,
    pub starts_at: Option<OffsetDateTime>,
    pub ends_at: Option<OffsetDateTime>,
    /// The JSON as stored (pretty, keys in the admin's order) and its SHA-256.
    pub source: String,
    pub hash: Vec<u8>,
}

impl Validated {
    /// The hash stored with a revision's source.
    pub fn hash_of(source: &str) -> Vec<u8> {
        Sha256::digest(source.as_bytes()).to_vec()
    }
}

const KEYS: [&str; 8] = [
    "sku",
    "plan",
    "name",
    "description",
    "prices",
    "grants",
    "max_per_user",
    "active_window",
];

/// `[a-z0-9]+(-[a-z0-9]+)*`: a SKU or a plan slug.
pub fn is_slug(s: &str, max_chars: usize) -> bool {
    !s.is_empty()
        && s.len() <= max_chars
        && s.split('-').all(|w| {
            !w.is_empty()
                && w.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn text<'a>(
    obj: &'a Map<String, Value>,
    key: &str,
    required: bool,
    max_chars: usize,
    errors: &mut Vec<FieldError>,
) -> Option<&'a str> {
    match obj.get(key) {
        None | Some(Value::Null) if !required => None,
        None | Some(Value::Null) => {
            errors.push(err(key, "is required"));
            None
        }
        Some(Value::String(s)) => {
            let n = s.chars().count();
            if required && s.trim().is_empty() {
                errors.push(err(key, "must not be empty"));
            } else if n > max_chars {
                errors.push(err(key, format!("must be at most {max_chars} characters")));
            } else if s.chars().any(|c| c.is_control() && c != '\n') {
                errors.push(err(key, "must not contain control characters"));
            }
            Some(s.as_str())
        }
        Some(_) => {
            errors.push(err(key, "must be a string"));
            None
        }
    }
}

/// `/a/0/b` (a JSON pointer) → `.a[0].b`.
fn pointer_to_path(pointer: &str) -> String {
    pointer
        .split('/')
        .skip(1)
        .map(|seg| {
            let seg = seg.replace("~1", "/").replace("~0", "~");
            if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
                format!("[{seg}]")
            } else {
                format!(".{seg}")
            }
        })
        .collect()
}

/// Checks `params` against `schema`, as `grants[i].params…` errors.
pub fn check_params(i: usize, schema: &Value, params: &Value) -> Vec<FieldError> {
    let base = format!("grants[{i}].params");
    match jsonschema::validator_for(schema) {
        Err(e) => vec![err(base, format!("the app's schema does not compile: {e}"))],
        Ok(v) => v
            .iter_errors(params)
            .map(|e| {
                err(
                    format!("{base}{}", pointer_to_path(e.instance_path().as_str())),
                    e.to_string(),
                )
            })
            .collect(),
    }
}

/// Checks and resolves a product JSON (see the module docs). `registry` says which grant types exist.
pub fn validate(
    json: &str,
    config: &Config,
    registry: &Registry,
) -> Result<Validated, Vec<FieldError>> {
    let l = &config.limits.shop;
    if json.len() > l.product_json_bytes {
        return Err(vec![err(
            "json",
            format!("must be at most {} bytes", l.product_json_bytes),
        )]);
    }
    let root: Value = serde_json::from_str(json)
        .map_err(|e| vec![err("json", format!("is not valid JSON: {e}"))])?;
    let Value::Object(obj) = &root else {
        return Err(vec![err("json", "must be an object")]);
    };
    let mut errors = Vec::new();
    for k in obj.keys().filter(|k| !KEYS.contains(&k.as_str())) {
        errors.push(err(k.as_str(), "is not a product field"));
    }
    let sku = text(obj, "sku", true, l.sku_chars, &mut errors).unwrap_or_default();
    if !sku.is_empty() && !is_slug(sku, l.sku_chars) {
        errors.push(err(
            "sku",
            "must be lower-case letters and digits in groups joined by -",
        ));
    }
    let plan = text(obj, "plan", true, l.slug_chars, &mut errors).unwrap_or_default();
    if !plan.is_empty() && !is_slug(plan, l.slug_chars) {
        errors.push(err("plan", "must be a plan's slug"));
    }
    let name = text(obj, "name", true, l.name_chars, &mut errors).unwrap_or_default();
    let description =
        text(obj, "description", false, l.description_chars, &mut errors).unwrap_or_default();

    // Grants first: the prices depend on whether coins are granted.
    let mut grants = Vec::new();
    match obj.get("grants") {
        Some(Value::Array(a)) if a.is_empty() => {
            errors.push(err("grants", "must list at least one grant"))
        }
        Some(Value::Array(a)) if a.len() > l.grants_per_product => errors.push(err(
            "grants",
            format!("must list at most {} grants", l.grants_per_product),
        )),
        Some(Value::Array(a)) => {
            for (i, g) in a.iter().enumerate() {
                if let Some(g) = check_grant(i, g, config, registry, &mut errors) {
                    grants.push(g);
                }
            }
        }
        Some(_) => errors.push(err("grants", "must be a list")),
        None => errors.push(err("grants", "is required")),
    }
    let grants_coins = grants.iter().any(|g| g.kind == WALLET_COINS);

    let prices = check_prices(obj.get("prices"), config, grants_coins, &mut errors);

    let max_per_user = match obj.get("max_per_user") {
        None | Some(Value::Null) => None,
        Some(v) => match v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n >= 1)
        {
            Some(n) => Some(n),
            None => {
                errors.push(err("max_per_user", "must be a positive integer or null"));
                None
            }
        },
    };
    let (starts_at, ends_at) = check_window(obj.get("active_window"), &mut errors);

    if !errors.is_empty() {
        return Err(errors);
    }
    let source =
        serde_json::to_string_pretty(&root).map_err(|e| vec![err("json", e.to_string())])?;
    let hash = Validated::hash_of(&source);
    Ok(Validated {
        sku: sku.to_owned(),
        plan: plan.to_owned(),
        name: name.trim().to_owned(),
        description: description.trim().to_owned(),
        prices,
        grants,
        max_per_user,
        starts_at,
        ends_at,
        source,
        hash,
    })
}

fn check_grant(
    i: usize,
    g: &Value,
    config: &Config,
    registry: &Registry,
    errors: &mut Vec<FieldError>,
) -> Option<Grant> {
    let at = |f: &str| format!("grants[{i}].{f}");
    let Value::Object(o) = g else {
        errors.push(err(format!("grants[{i}]"), "must be an object"));
        return None;
    };
    for k in o
        .keys()
        .filter(|k| !["type", "quantity", "params"].contains(&k.as_str()))
    {
        errors.push(err(at(k), "is not a grant field"));
    }
    let kind = match o.get("type") {
        Some(Value::String(s)) => s.clone(),
        _ => {
            errors.push(err(at("type"), "is required (a string)"));
            return None;
        }
    };
    let max = config.limits.shop.quantity_max;
    let quantity = match o.get("quantity").and_then(Value::as_i64) {
        Some(q) if (1..=max).contains(&q) => q,
        _ => {
            errors.push(err(
                at("quantity"),
                format!("must be an integer from 1 to {max}"),
            ));
            return None;
        }
    };
    let params = match o.get("params") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(p @ Value::Object(_)) => p.clone(),
        Some(_) => {
            errors.push(err(at("params"), "must be an object"));
            return None;
        }
    };
    if let Some(why) =
        crate::subscribers::owner(&kind).and_then(|app| config.subscriber_problem(app))
    {
        errors.push(err(
            at("type"),
            format!("its app is switched off by a configuration problem ({why})"),
        ));
        return None;
    }
    match registry.declared(&kind) {
        Ok(t) => {
            let found = check_params(i, &t.params_schema, &params);
            let ok = found.is_empty();
            errors.extend(found);
            ok.then_some(Grant {
                kind,
                quantity,
                params,
            })
        }
        Err(e) => {
            errors.push(err(at("type"), e.to_string()));
            None
        }
    }
}

fn check_prices(
    v: Option<&Value>,
    config: &Config,
    grants_coins: bool,
    errors: &mut Vec<FieldError>,
) -> Vec<Price> {
    let l = &config.limits.shop;
    let obj = match v {
        Some(Value::Object(o)) if o.is_empty() => {
            errors.push(err("prices", "must list at least one price"));
            return Vec::new();
        }
        Some(Value::Object(o)) if o.len() > l.prices_per_product => {
            errors.push(err(
                "prices",
                format!("must list at most {} prices", l.prices_per_product),
            ));
            return Vec::new();
        }
        Some(Value::Object(o)) => o,
        Some(_) => {
            errors.push(err("prices", "must be an object of currency: amount"));
            return Vec::new();
        }
        None => {
            errors.push(err("prices", "is required"));
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    let mut coin_source: Option<(usize, Option<String>)> = None;
    for (code, amount) in obj {
        let at = format!("prices.{code}");
        if code == COIN {
            if grants_coins {
                errors.push(err(at, "coins cannot be bought with coins"));
                continue;
            }
            match amount {
                Value::String(s) if s == "auto" => coin_source = Some((out.len(), None)),
                Value::String(s) if s.starts_with("auto:") => {
                    coin_source = Some((out.len(), Some(s["auto:".len()..].to_owned())));
                }
                v => match v.as_i64() {
                    Some(n) if (1..=l.coin_price_max).contains(&n) => out.push(Price {
                        currency: COIN.to_owned(),
                        amount: n,
                    }),
                    _ => errors.push(err(
                        at,
                        format!(
                            "must be from 1 to {} coins, \"auto\" or \"auto:<currency>\"",
                            l.coin_price_max
                        ),
                    )),
                },
            }
            continue;
        }
        if !currency::is_money(code) {
            errors.push(err(
                at,
                "is not a currency the store knows (ISO 4217, lower case)",
            ));
            continue;
        }
        match amount.as_i64() {
            Some(n)
                if (1..=l.price_max_minor).contains(&n) && n % currency::stripe_step(code) != 0 =>
            {
                errors.push(err(
                    at,
                    format!(
                        "Stripe takes {} amounts only in multiples of {} minor units",
                        code.to_uppercase(),
                        currency::stripe_step(code)
                    ),
                ));
            }
            Some(n) if (1..=l.price_max_minor).contains(&n) => out.push(Price {
                currency: code.clone(),
                amount: n,
            }),
            _ => errors.push(err(
                at,
                format!(
                    "must be an integer amount in minor units, from 1 to {}",
                    l.price_max_minor
                ),
            )),
        }
    }
    if let Some((pos, named)) = coin_source {
        let factors = &config.coins.per_major_unit;
        let source = match &named {
            Some(c) => out.iter().find(|p| &p.currency == c),
            None => out
                .iter()
                .find(|p| p.currency != COIN && factors.contains_key(&p.currency)),
        };
        let resolved = match source {
            None => Err(match named {
                Some(c) => format!("auto:{c} needs a {c} price"),
                None => "auto needs a price in a currency with a coin factor".to_owned(),
            }),
            Some(p) => factors
                .get(&p.currency)
                .and_then(|f| Factor::parse(f))
                .ok_or_else(|| format!("there is no coin factor for {}", p.currency))
                .and_then(|f| {
                    currency::coins_for(&p.currency, p.amount, f).map_err(|e| e.to_string())
                }),
        };
        match resolved {
            Ok(n) if n <= l.coin_price_max => out.insert(
                pos.min(out.len()),
                Price {
                    currency: COIN.to_owned(),
                    amount: n,
                },
            ),
            Ok(_) => errors.push(err(
                "prices.coin",
                format!("comes to more than {} coins", l.coin_price_max),
            )),
            Err(m) => errors.push(err("prices.coin", m)),
        }
    }
    let distinct: BTreeSet<_> = out.iter().map(|p| &p.currency).collect();
    if distinct.len() != out.len() {
        errors.push(err("prices", "lists a currency twice"));
    }
    out
}

fn check_window(
    v: Option<&Value>,
    errors: &mut Vec<FieldError>,
) -> (Option<OffsetDateTime>, Option<OffsetDateTime>) {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return (None, None);
    };
    let Value::Object(o) = v else {
        errors.push(err(
            "active_window",
            "must be an object with starts_at and ends_at",
        ));
        return (None, None);
    };
    let mut time = |k: &str| match o.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match OffsetDateTime::parse(s, &Rfc3339) {
            Ok(t) => Some(t),
            Err(_) => {
                errors.push(err(
                    format!("active_window.{k}"),
                    "must be an RFC 3339 time",
                ));
                None
            }
        },
        Some(_) => {
            errors.push(err(
                format!("active_window.{k}"),
                "must be an RFC 3339 time",
            ));
            None
        }
    };
    let (s, e) = (time("starts_at"), time("ends_at"));
    if let (Some(s), Some(e)) = (s, e)
        && s >= e
    {
        errors.push(err("active_window", "must start before it ends"));
    }
    (s, e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscribers::GrantType;
    use serde_json::json;

    fn registry() -> Registry {
        Registry::for_tests(
            "baldosa",
            vec![GrantType {
                kind: "baldosa.tile_pass".into(),
                name: "Tile pass".into(),
                unit: Some("pass".into()),
                revocable: true,
                params_schema: json!({ "type": "object", "required": ["days"], "additionalProperties": false,
                    "properties": { "days": { "type": "integer", "minimum": 1, "maximum": 60 } } }),
            }],
        )
    }

    fn config() -> Config {
        Config::defaults().unwrap()
    }

    fn paths(r: Result<Validated, Vec<FieldError>>) -> Vec<String> {
        r.unwrap_err().into_iter().map(|e| e.path).collect()
    }

    #[test]
    fn a_good_product_resolves_auto_coins() {
        let j = json!({
            "sku": "tiles-3-renew-2", "plan": "baldosa-tiles", "name": "Starter pack",
            "prices": { "usd": 1000, "eur": 950, "coin": "auto:eur", "jpy": 1500 },
            "grants": [ { "type": "baldosa.tile_pass", "quantity": 3, "params": { "days": 30 } } ],
            "max_per_user": null
        });
        let v = validate(&j.to_string(), &config(), &registry()).unwrap();
        let cur: Vec<_> = v
            .prices
            .iter()
            .map(|p| (p.currency.as_str(), p.amount))
            .collect();
        // 9.50 EUR × 5.5 = 52.25 → 53 coins, in the admin's position.
        assert_eq!(
            cur,
            [("usd", 1000), ("eur", 950), ("coin", 53), ("jpy", 1500)]
        );
        assert_eq!(v.hash.len(), 32);
        assert!(v.source.find("\"sku\"") < v.source.find("\"prices\""));
        // "auto" picks the first currency with a factor.
        let j2 = json!({ "sku": "a", "plan": "p", "name": "n", "prices": { "jpy": 100, "usd": 400, "coin": "auto" },
            "grants": [ { "type": "baldosa.tile_pass", "quantity": 1, "params": { "days": 30 } } ] });
        let v2 = validate(&j2.to_string(), &config(), &registry()).unwrap();
        assert_eq!(
            v2.prices[2],
            Price {
                currency: "coin".into(),
                amount: 20
            }
        );
    }

    #[test]
    fn schema_errors_name_the_field() {
        let j = json!({ "sku": "x", "plan": "p", "name": "n", "prices": { "usd": 100 },
            "grants": [ { "type": "baldosa.tile_pass", "quantity": 1, "params": { "days": 0 } } ] });
        let e = validate(&j.to_string(), &config(), &registry()).unwrap_err();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].path, "grants[0].params.days");
        assert!(e[0].message.contains("minimum"), "{}", e[0].message);
        let j = json!({ "sku": "x", "plan": "p", "name": "n", "prices": { "usd": 100 },
            "grants": [ { "type": "baldosa.tile_pass", "quantity": 1, "params": { "hours": 3 } } ] });
        assert_eq!(
            paths(validate(&j.to_string(), &config(), &registry())),
            ["grants[0].params", "grants[0].params"]
        );
    }

    #[test]
    fn refuses_what_is_wrong() {
        let j = json!({ "sku": "Bad SKU", "plan": "p", "name": "", "colour": 1,
            "prices": { "usd": 0, "xyz": 5, "coin": "auto:gbp" },
            "grants": [ { "type": "finexito.plan", "quantity": 1 }, { "type": "wallet.coins", "quantity": 0 } ] });
        let mut p = paths(validate(&j.to_string(), &config(), &registry()));
        p.sort();
        assert_eq!(
            p,
            [
                "colour",
                "grants[0].type",
                "grants[1].quantity",
                "name",
                "prices.coin",
                "prices.usd",
                "prices.xyz",
                "sku"
            ]
        );
        // Coins are not sold for coins.
        let j = json!({ "sku": "coins-100", "plan": "coins", "name": "100 coins",
            "prices": { "usd": 2000, "coin": 5 }, "grants": [ { "type": "wallet.coins", "quantity": 100 } ] });
        assert_eq!(
            paths(validate(&j.to_string(), &config(), &registry())),
            ["prices.coin"]
        );
        assert_eq!(paths(validate("[1]", &config(), &registry())), ["json"]);
        assert_eq!(paths(validate("{", &config(), &registry())), ["json"]);
    }

    #[test]
    fn pointers_become_paths() {
        assert_eq!(pointer_to_path(""), "");
        assert_eq!(pointer_to_path("/days"), ".days");
        assert_eq!(pointer_to_path("/a/0/b~1c"), ".a[0].b/c");
    }
}
