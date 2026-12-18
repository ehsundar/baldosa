//! The committed BUI contracts in `bui/contracts/` (`bui/docs/server-driven-ui.md` §14): the JSON Schema
//! and the conformance fixtures every renderer is tested against.
//!
//! Output is deterministic: object keys sorted recursively, two-space indentation, trailing newline.
//! `cargo run --bin bui-contracts` writes the files; `-- --check` fails if they differ. Apps that commit
//! contracts of their own use [`render`] for the same format.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

/// Directory of the conformance fixtures, relative to the contracts directory. Every `*.json` in it is
/// generated: files the code no longer produces are removed by [`write`] and reported by [`stale`].
pub const FIXTURES_DIR: &str = "bui-fixtures";

/// One generated contract file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    /// Path relative to the contracts directory, `/`-separated.
    pub file_name: String,
    pub contents: String,
}

/// `bui/contracts/`, as seen from this crate's source tree.
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts")
}

/// The schema, the fixtures and their manifest `index.json`, rendered.
pub fn generate() -> Vec<Contract> {
    let fixtures = crate::fixtures::all();
    let mut out = vec![
        Contract {
            file_name: "bui.schema.json".into(),
            contents: render(crate::json_schema()),
        },
        Contract {
            file_name: format!("{FIXTURES_DIR}/index.json"),
            contents: render(crate::fixtures::index(&fixtures)),
        },
    ];
    for f in fixtures {
        out.push(Contract {
            file_name: format!("{FIXTURES_DIR}/{}", f.file_name()),
            contents: render(f.document),
        });
    }
    out
}

/// Writes every contract into `dir`, creating it if needed, and removes orphaned fixture files.
pub fn write(dir: &Path) -> io::Result<()> {
    let contracts = generate();
    for orphan in orphans(dir, &contracts)? {
        fs::remove_file(dir.join(orphan))?;
    }
    for contract in contracts {
        let path = dir.join(&contract.file_name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, contract.contents)?;
    }
    Ok(())
}

/// Contracts in `dir` that are missing, differ from what the code generates, or are fixture files the
/// code no longer produces.
pub fn stale(dir: &Path) -> io::Result<Vec<String>> {
    let contracts = generate();
    let mut out = orphans(dir, &contracts)?;
    for contract in contracts {
        let current = fs::read_to_string(dir.join(&contract.file_name)).ok();
        if current.as_deref() != Some(contract.contents.as_str()) {
            out.push(contract.file_name);
        }
    }
    Ok(out)
}

/// Files in the fixtures directory that the code no longer produces.
fn orphans(dir: &Path, contracts: &[Contract]) -> io::Result<Vec<String>> {
    let Ok(entries) = fs::read_dir(dir.join(FIXTURES_DIR)) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let rel = format!("{FIXTURES_DIR}/{name}");
        if name.ends_with(".json") && !contracts.iter().any(|c| c.file_name == rel) {
            out.push(rel);
        }
    }
    out.sort();
    Ok(out)
}

/// Pretty JSON with object keys sorted recursively and a trailing newline.
pub fn render(value: Value) -> String {
    // Serialising a `Value` cannot fail: its keys are strings and it holds no non-finite floats.
    let mut text = serde_json::to_string_pretty(&sorted(value)).unwrap_or_default();
    text.push('\n');
    text
}

/// Recursively sorts object keys, independent of serde_json's `preserve_order` feature.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, sorted(v)))
                    .collect::<Map<_, _>>(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_are_sorted_recursively() {
        let text = render(json!({ "b": 1, "a": { "d": [ { "z": 0, "y": 0 } ], "c": 2 } }));
        assert_eq!(
            text.split_whitespace().collect::<String>(),
            r#"{"a":{"c":2,"d":[{"y":0,"z":0}]},"b":1}"#
        );
        assert!(text.ends_with("}\n"));
    }

    #[test]
    fn generation_is_deterministic() {
        assert_eq!(generate(), generate());
    }

    #[test]
    fn committed_contracts_match_the_code() {
        assert_eq!(
            stale(&default_dir()).unwrap(),
            Vec::<String>::new(),
            "run `just gen`"
        );
    }

    #[test]
    fn stale_reports_missing_and_orphaned_files() {
        let dir = std::env::temp_dir().join(format!("bui-contracts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(stale(&dir).unwrap().len(), generate().len());
        write(&dir).unwrap();
        assert!(stale(&dir).unwrap().is_empty());

        let orphan = dir.join("bui-fixtures/component.retired.json");
        fs::write(&orphan, "{}").unwrap();
        assert_eq!(
            stale(&dir).unwrap(),
            ["bui-fixtures/component.retired.json"]
        );
        write(&dir).unwrap();
        assert!(!orphan.exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
