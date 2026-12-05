//! Conformance fixtures against the JSON Schema (`docs/12-server-driven-ui.md` §14).
//!
//! - every conforming fixture validates against `bui.schema.json` and round-trips through the types;
//! - every `compat.*` fixture is rejected by the schema (it simulates a newer server);
//! - every component, action, island and `ActionResult` status of the schema appears in a fixture.
//!
//! The committed copies in `baldosa/contracts/` are checked by `baldosa gen-contracts --check`.

use std::collections::BTreeSet;

use bui::{BuiDocument, fixtures};
use serde_json::Value;

fn validator(schema: &Value) -> jsonschema::Validator {
    jsonschema::validator_for(schema).unwrap_or_else(|e| panic!("schema does not compile: {e}"))
}

fn errors(v: &jsonschema::Validator, doc: &Value) -> Vec<String> {
    v.iter_errors(doc)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .collect()
}

#[test]
fn fixtures_validate_against_the_schema_and_round_trip() {
    let v = validator(&bui::json_schema());
    for f in fixtures::all() {
        let errs = errors(&v, &f.document);
        if f.conforms {
            assert!(errs.is_empty(), "{}: {errs:#?}", f.name);
            let decoded: BuiDocument = serde_json::from_value(f.document.clone()).unwrap();
            assert_eq!(
                serde_json::to_value(decoded).unwrap(),
                f.document,
                "{}",
                f.name
            );
        } else {
            assert!(!errs.is_empty(), "{} must not match the 1.0 schema", f.name);
        }
    }
}

/// `const` values of the discriminator `prop` in a `$defs` entry's `oneOf`.
fn discriminators(schema: &Value, def: &str, prop: &str) -> BTreeSet<String> {
    schema["$defs"][def]["oneOf"]
        .as_array()
        .unwrap_or_else(|| panic!("{def} has no oneOf"))
        .iter()
        .filter_map(|v| v["properties"][prop]["const"].as_str().map(str::to_owned))
        .collect()
}

/// Every value of `prop` in objects anywhere in `doc`.
fn collect(doc: &Value, prop: &str, out: &mut BTreeSet<String>) {
    match doc {
        Value::Object(map) => {
            if let Some(Value::String(s)) = map.get(prop) {
                out.insert(s.clone());
            }
            map.values().for_each(|v| collect(v, prop, out));
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, prop, out)),
        _ => {}
    }
}

#[test]
fn fixtures_cover_every_component_action_island_and_status() {
    let schema = bui::json_schema();
    let conforming: Vec<_> = fixtures::all().into_iter().filter(|f| f.conforms).collect();
    let mut types = BTreeSet::new();
    let mut islands = BTreeSet::new();
    let mut statuses = BTreeSet::new();
    for f in &conforming {
        collect(&f.document, "type", &mut types);
        collect(&f.document, "island", &mut islands);
        collect(&f.document, "status", &mut statuses);
    }
    for (def, prop, seen) in [
        ("Component", "type", &types),
        ("Action", "type", &types),
        ("Native", "island", &islands),
        ("ActionResult", "status", &statuses),
    ] {
        let expected = discriminators(&schema, def, prop);
        assert!(!expected.is_empty(), "{def}");
        let missing: Vec<_> = expected.difference(seen).collect();
        assert!(missing.is_empty(), "{def} without a fixture: {missing:?}");
    }
    // One dedicated fixture per component, island and action.
    let names: BTreeSet<_> = conforming.iter().map(|f| f.name).collect();
    for (def, prop, prefix) in [
        ("Component", "type", "component"),
        ("Native", "island", "island"),
        ("Action", "type", "action"),
    ] {
        for t in discriminators(&schema, def, prop) {
            if t == "native" {
                continue; // covered by the island.* fixtures
            }
            assert!(
                names.contains(format!("{prefix}.{t}").as_str()),
                "missing {prefix}.{t}"
            );
        }
    }
}
