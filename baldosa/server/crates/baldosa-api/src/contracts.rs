//! Generates the committed contracts in `contracts/` (`docs/10-development.md` §2).
//!
//! Output is deterministic: object keys sorted recursively, two-space indentation, trailing newline.
//! `baldosa gen-contracts` writes the files; `baldosa gen-contracts --check` fails if they differ.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;
use serde_json::{Map, Value};
use utoipa::OpenApi;

use crate::routes::openapi::ApiDoc;

pub mod grid_vectors;

/// One generated contract file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    /// Path relative to the contracts directory, `/`-separated.
    pub file_name: String,
    pub contents: String,
}

/// Directory of the BUI conformance fixtures, relative to the contracts directory. Every `*.json` in
/// it is generated: files the code no longer produces are removed by [`write`] and reported by [`stale`].
pub const BUI_FIXTURES_DIR: &str = "bui-fixtures";

/// The repository's `contracts/` directory, as seen from this crate's source tree.
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../contracts")
}

/// Every contract, rendered.
pub fn generate() -> anyhow::Result<Vec<Contract>> {
    let openapi = serde_json::to_value(ApiDoc::openapi()).context("serialising OpenAPI")?;
    let mut contracts = vec![
        Contract {
            file_name: "openapi.json".into(),
            contents: render(openapi)?,
        },
        Contract {
            file_name: "bui.schema.json".into(),
            contents: render(baldosa_ui::json_schema())?,
        },
        Contract {
            file_name: "grid_vectors.json".into(),
            contents: render(grid_vectors::generate()?)?,
        },
    ];
    contracts.extend(public_contracts()?);
    contracts.extend(bui_fixtures()?);
    Ok(contracts)
}

/// BUI conformance fixtures (`contracts/bui-fixtures/*.json`) and their manifest `index.json`
/// (`docs/12-server-driven-ui.md` §14).
pub fn bui_fixtures() -> anyhow::Result<Vec<Contract>> {
    let fixtures = baldosa_ui::fixtures::all();
    let mut out = vec![Contract {
        file_name: format!("{BUI_FIXTURES_DIR}/index.json"),
        contents: render(baldosa_ui::fixtures::index(&fixtures))?,
    }];
    for f in fixtures {
        out.push(Contract {
            file_name: format!("{BUI_FIXTURES_DIR}/{}", f.file_name()),
            contents: render(f.document)?,
        });
    }
    Ok(out)
}

/// Files in the generated fixtures directory that the code no longer produces.
fn orphans(dir: &Path, contracts: &[Contract]) -> anyhow::Result<Vec<String>> {
    let Ok(entries) = fs::read_dir(dir.join(BUI_FIXTURES_DIR)) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let rel = format!("{BUI_FIXTURES_DIR}/{name}");
        if name.ends_with(".json") && !contracts.iter().any(|c| c.file_name == rel) {
            out.push(rel);
        }
    }
    out.sort();
    Ok(out)
}

/// JSON Schemas of the documents in the public bucket (`contracts/public/*.schema.json`), so clients
/// can generate types for `world.json`, chunk and tile-detail documents.
pub fn public_contracts() -> anyhow::Result<Vec<Contract>> {
    crate::published::json_schemas()
        .into_iter()
        .map(|(file_name, schema)| {
            Ok(Contract {
                file_name: file_name.to_owned(),
                contents: render(schema)?,
            })
        })
        .collect()
}

/// Writes every contract into `dir`, creating it if needed, and removes orphaned fixture files.
pub fn write(dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let contracts = generate()?;
    for orphan in orphans(dir, &contracts)? {
        let path = dir.join(orphan);
        fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    }
    for contract in contracts {
        let path = dir.join(&contract.file_name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        fs::write(&path, contract.contents)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Names of contracts in `dir` that are missing, differ from what the code generates, or are fixture
/// files the code no longer produces.
pub fn stale(dir: &Path) -> anyhow::Result<Vec<String>> {
    let contracts = generate()?;
    let mut out = orphans(dir, &contracts)?;
    for contract in contracts {
        let current = fs::read_to_string(dir.join(&contract.file_name)).ok();
        if current.as_deref() != Some(contract.contents.as_str()) {
            out.push(contract.file_name);
        }
    }
    Ok(out)
}

fn render(value: Value) -> anyhow::Result<String> {
    let mut text = serde_json::to_string_pretty(&sorted(value))?;
    text.push('\n');
    Ok(text)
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
    fn generation_is_deterministic() {
        assert_eq!(generate().unwrap(), generate().unwrap());
    }

    #[test]
    fn files_end_with_a_newline_and_parse() {
        for c in generate().unwrap() {
            assert!(c.contents.ends_with("}\n"), "{}", c.file_name);
            let _: Value = serde_json::from_str(&c.contents).unwrap();
        }
    }

    #[test]
    fn keys_are_sorted_recursively() {
        let text = render(json!({ "b": 1, "a": { "d": [ { "z": 0, "y": 0 } ], "c": 2 } })).unwrap();
        assert_eq!(
            text.split_whitespace().collect::<String>(),
            r#"{"a":{"c":2,"d":[{"y":0,"z":0}]},"b":1}"#
        );
    }

    #[test]
    fn openapi_lists_the_m0_endpoints() {
        let openapi = serde_json::to_value(ApiDoc::openapi()).unwrap();
        for path in ["/healthz", "/readyz", "/v1/config", "/v1/openapi.json"] {
            assert!(openapi["paths"][path].is_object(), "{path}");
        }
        assert!(openapi["components"]["schemas"]["ClientConfig"].is_object());
    }

    #[test]
    fn stale_reports_missing_files() {
        let dir = std::env::temp_dir().join(format!("baldosa-contracts-{}", uuid::Uuid::now_v7()));
        let missing = stale(&dir).unwrap();
        assert_eq!(
            missing[..7],
            [
                "openapi.json",
                "bui.schema.json",
                "grid_vectors.json",
                "public/world.schema.json",
                "public/chunk.schema.json",
                "public/listing.schema.json",
                "bui-fixtures/index.json",
            ]
        );
        assert_eq!(missing.len(), generate().unwrap().len());
        write(&dir).unwrap();
        assert!(stale(&dir).unwrap().is_empty());

        // A fixture the code no longer generates is reported, then removed by `write`.
        let orphan = dir.join("bui-fixtures/component.retired.json");
        fs::write(&orphan, "{}").unwrap();
        assert_eq!(
            stale(&dir).unwrap(),
            ["bui-fixtures/component.retired.json"]
        );
        write(&dir).unwrap();
        assert!(!orphan.exists());
        assert!(stale(&dir).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
