//! Generates Baldosa's committed contracts in `tiles/contracts/` (`docs/10-development.md` §2). The
//! BUI schema and fixtures are the `bui` crate's, in `bui/contracts/` (`bui-contracts`).
//!
//! Output is deterministic: object keys sorted recursively, two-space indentation, trailing newline.
//! `baldosa tiles gen-contracts` writes the files; `baldosa tiles gen-contracts --check` fails if they differ.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;
use bui::contracts::render;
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

/// The repository's `contracts/` directory, as seen from this crate's source tree.
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../contracts")
}

/// Every contract, rendered.
pub fn generate() -> anyhow::Result<Vec<Contract>> {
    let openapi = serde_json::to_value(ApiDoc::openapi()).context("serialising OpenAPI")?;
    let mut contracts = vec![
        Contract {
            file_name: "openapi.json".into(),
            contents: render(openapi),
        },
        Contract {
            file_name: "grid_vectors.json".into(),
            contents: render(grid_vectors::generate()?),
        },
    ];
    contracts.extend(public_contracts()?);
    Ok(contracts)
}

/// JSON Schemas of the documents in the public bucket (`contracts/public/*.schema.json`), so clients
/// can generate types for `world.json`, chunk and tile-detail documents.
pub fn public_contracts() -> anyhow::Result<Vec<Contract>> {
    crate::published::json_schemas()
        .into_iter()
        .map(|(file_name, schema)| {
            Ok(Contract {
                file_name: file_name.to_owned(),
                contents: render(schema),
            })
        })
        .collect()
}

/// Writes every contract into `dir`, creating it if needed.
pub fn write(dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    for contract in generate()? {
        let path = dir.join(&contract.file_name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        fs::write(&path, contract.contents)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// Names of contracts in `dir` that are missing or differ from what the code generates.
pub fn stale(dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for contract in generate()? {
        let current = fs::read_to_string(dir.join(&contract.file_name)).ok();
        if current.as_deref() != Some(contract.contents.as_str()) {
            out.push(contract.file_name);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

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
            missing,
            [
                "openapi.json",
                "grid_vectors.json",
                "public/world.schema.json",
                "public/chunk.schema.json",
                "public/listing.schema.json",
            ]
        );
        assert_eq!(missing.len(), generate().unwrap().len());
        write(&dir).unwrap();
        assert!(stale(&dir).unwrap().is_empty());

        fs::remove_dir_all(&dir).unwrap();
    }
}
