//! Documents published to the public bucket (`tiles/docs/published-content.md` §2–3) and their keys.
//!
//! These types are the contract for clients: their JSON Schemas are generated into `contracts/public/`.
//! Bump [`SCHEMA_VERSION`] (and republish everything) when a document's shape changes incompatibly.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tiles_core::grid::{ChunkCoord, WorldBounds};
use time::OffsetDateTime;
use uuid::Uuid;

/// `schema` field of every published document.
pub const SCHEMA_VERSION: u32 = 1;

/// Key of the world manifest, the only mutable public object.
pub const WORLD_KEY: &str = "world.json";

/// `c/{cx}_{cy}/v{version}.json`.
pub fn chunk_key(coord: ChunkCoord, version: i64) -> String {
    coord.object_key(version.unsigned_abs())
}

/// `l/{listing_id}/r{rev}.json`.
pub fn listing_key(listing: Uuid, rev: i32) -> String {
    format!("{}r{rev}.json", listing_prefix(listing))
}

/// `l/{listing_id}/r{rev}.bui-{major}.json`: the pre-built public tile sheet (`tiles/docs/published-content.md`
/// §4) for BUI major version `major` of [`bui::BUI_BASELINE`]. Clients derive `major` from
/// `world.json`'s `bui_baseline` and `listing` + `rev` from the chunk tile.
pub fn listing_sheet_key(listing: Uuid, rev: i32) -> String {
    let major = bui::BUI_BASELINE
        .split('.')
        .next()
        .unwrap_or(bui::BUI_BASELINE);
    format!("{}r{rev}.bui-{major}.json", listing_prefix(listing))
}

/// Every object of a listing lives under `l/{listing_id}/`.
pub fn listing_prefix(listing: Uuid) -> String {
    format!("l/{listing}/")
}

/// `n` of `c/{cx}_{cy}/v{n}.json`; any other key gives `None`.
pub fn chunk_version_of_key(key: &str) -> Option<i64> {
    let name = key.strip_prefix("c/")?.split_once('/')?.1;
    let digits = name.strip_prefix('v')?.strip_suffix(".json")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The revision of an object under `l/{listing_id}/`: `r{rev}.json` and `r{rev}.bui-{major}.json`
/// give `Some(rev)`; any other key gives `None`.
pub fn listing_rev_of_key(key: &str) -> Option<i32> {
    let name = key.strip_prefix("l/")?.split_once('/')?.1;
    let (rev, rest) = name.strip_prefix('r')?.split_once('.')?;
    let well_formed = !rev.is_empty()
        && rev.bytes().all(|b| b.is_ascii_digit())
        && (rest == "json" || (rest.starts_with("bui-") && rest.ends_with(".json")));
    if well_formed { rev.parse().ok() } else { None }
}

/// `i/{image_id}/{size}.webp`.
pub fn image_key(image: Uuid, size_px: u32) -> String {
    format!("{}/{size_px}.webp", image_prefix(image))
}

/// `i/{image_id}`: every variant of an image lives under `i/{image_id}/`.
pub fn image_prefix(image: Uuid) -> String {
    format!("i/{image}")
}

/// The image id of a key under `i/`; `None` for any other key.
pub fn image_of_key(key: &str) -> Option<Uuid> {
    key.strip_prefix("i/")?.split_once('/')?.0.parse().ok()
}

/// `world.json`: world outline, versions of every non-empty chunk, BUI baseline and publish time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "WorldDocument")]
pub struct WorldDocument {
    /// Document schema version (currently 1).
    pub schema: u32,
    /// Bumped whenever the bounds change (world growth).
    pub world_version: i64,
    pub bounds: Bounds,
    /// Published version of every chunk with at least one occupied tile, keyed `"{cx},{cy}"`.
    /// Chunks not listed are empty. Fetch `c/{cx}_{cy}/v{version}.json`.
    pub chunks: BTreeMap<String, i64>,
    /// BUI version of the pre-built public screens (`tiles/docs/published-content.md` §4).
    pub bui_baseline: String,
    /// When this manifest was written (RFC 3339, UTC, whole seconds).
    #[serde(with = "time::serde::rfc3339")]
    #[schemars(with = "String", extend("format" = "date-time"))]
    pub published_at: OffsetDateTime,
}

/// Inclusive world bounds; always contain `(0, 0)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    pub min_x: i32,
    pub max_x: i32,
    pub min_y: i32,
    pub max_y: i32,
}

impl From<WorldBounds> for Bounds {
    fn from(b: WorldBounds) -> Self {
        Self {
            min_x: b.min_x(),
            max_x: b.max_x(),
            min_y: b.min_y(),
            max_y: b.max_y(),
        }
    }
}

/// `c/{cx}_{cy}/v{version}.json`: the occupied tiles of one 32 × 32 chunk. Immutable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "ChunkDocument")]
pub struct ChunkDocument {
    pub schema: u32,
    pub cx: i32,
    pub cy: i32,
    pub version: i64,
    /// Occupied tiles only, ordered by `y` then `x`.
    pub tiles: Vec<ChunkTile>,
    /// Tiles that show nothing and are not free either (no ad yet, a hidden one, or the previous owner's
    /// grace window), ordered by `y` then `x`; left out when there are none. Every tile in neither list
    /// is free.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken: Vec<TilePosition>,
}

/// One occupied tile: everything the renderer needs at every zoom level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChunkTile {
    /// Canonical tile coordinates (absolute, inside the world bounds).
    pub x: i32,
    pub y: i32,
    /// Tile colour `#RRGGBB` (upper-case hex), drawn at L0.
    #[schemars(regex(pattern = r"^#[0-9A-F]{6}$"))]
    pub accent: String,
    /// Tile image id: variants at `i/{image}/{64,256,1024}.webp`.
    pub image: Uuid,
    pub title: String,
    /// Listing id; with `rev`, the tile detail at `l/{listing}/r{rev}.json`.
    pub listing: Uuid,
    pub rev: i32,
}

/// `l/{listing}/r{rev}.json`: public tile detail. Immutable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "ListingDocument")]
pub struct ListingDocument {
    pub schema: u32,
    pub listing: Uuid,
    pub rev: i32,
    pub tile: TilePosition,
    pub title: String,
    pub description: String,
    pub link_url: Option<String>,
    pub contact: Option<String>,
    #[schemars(regex(pattern = r"^#[0-9A-F]{6}$"))]
    pub accent: String,
    /// Image ids in order; `images[0]` is the tile image, the rest are detail images.
    pub images: Vec<Uuid>,
    pub owner: Owner,
    /// End of the paid rental period; `null` while no rental backs the tile (seed data before M4).
    #[serde(with = "time::serde::rfc3339::option")]
    #[schemars(with = "Option<String>", extend("format" = "date-time"))]
    pub rented_until: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TilePosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub display_name: String,
    /// Avatar URL, if the owner has one.
    pub avatar: Option<String>,
}

/// JSON Schemas of the public documents, as `(file name under contracts/, schema)`.
pub fn json_schemas() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        (
            "public/world.schema.json",
            schemars::schema_for!(WorldDocument).to_value(),
        ),
        (
            "public/chunk.schema.json",
            schemars::schema_for!(ChunkDocument).to_value(),
        ),
        (
            "public/listing.schema.json",
            schemars::schema_for!(ListingDocument).to_value(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use time::macros::datetime;

    #[test]
    fn keys_follow_the_bucket_layout() {
        let id = Uuid::nil();
        assert_eq!(
            chunk_key(ChunkCoord { cx: 0, cy: -1 }, 42),
            "c/0_-1/v42.json"
        );
        assert_eq!(
            listing_key(id, 5),
            "l/00000000-0000-0000-0000-000000000000/r5.json"
        );
        assert_eq!(
            image_key(id, 64),
            "i/00000000-0000-0000-0000-000000000000/64.webp"
        );
    }

    #[test]
    fn chunk_versions_are_read_back_from_keys() {
        assert_eq!(chunk_version_of_key("c/0_-1/v42.json"), Some(42));
        assert_eq!(
            chunk_version_of_key(&chunk_key(ChunkCoord { cx: -3, cy: 7 }, 1)),
            Some(1)
        );
        for other in [
            "c/0_0/v.json",
            "c/0_0/vx.json",
            "c/0_0/v1.webp",
            "l/x/r1.json",
            "c/v1.json",
        ] {
            assert_eq!(chunk_version_of_key(other), None, "{other}");
        }
    }

    #[test]
    fn listing_revisions_are_read_back_from_keys() {
        let id = Uuid::nil();
        assert_eq!(listing_rev_of_key(&listing_key(id, 5)), Some(5));
        assert_eq!(
            listing_rev_of_key(&format!("l/{id}/r12.bui-1.json")),
            Some(12)
        );
        for other in [
            format!("l/{id}/notes.txt"),
            format!("l/{id}/r.json"),
            format!("l/{id}/rx.json"),
            format!("l/{id}/r5.webp"),
            "c/0_0/v1.json".to_owned(),
        ] {
            assert_eq!(listing_rev_of_key(&other), None, "{other}");
        }
    }

    #[test]
    fn world_document_matches_the_doc_example() {
        let doc = WorldDocument {
            schema: 1,
            world_version: 17,
            bounds: Bounds {
                min_x: -8,
                max_x: 7,
                min_y: -8,
                max_y: 7,
            },
            chunks: BTreeMap::from([("0,-1".into(), 42), ("-1,-1".into(), 7)]),
            bui_baseline: "1.0".into(),
            published_at: datetime!(2026-12-03 10:15:22 UTC),
        };
        let value = serde_json::to_value(&doc).unwrap();
        assert_eq!(
            value,
            json!({
                "schema": 1, "world_version": 17,
                "bounds": { "min_x": -8, "max_x": 7, "min_y": -8, "max_y": 7 },
                "chunks": { "0,-1": 42, "-1,-1": 7 },
                "bui_baseline": "1.0",
                "published_at": "2026-12-03T10:15:22Z"
            })
        );
        assert_eq!(serde_json::from_value::<WorldDocument>(value).unwrap(), doc);
    }

    #[test]
    fn listing_document_serialises_null_rental_end() {
        let doc = ListingDocument {
            schema: 1,
            listing: Uuid::nil(),
            rev: 5,
            tile: TilePosition { x: 3, y: -30 },
            title: "Ehsan's bakery".into(),
            description: String::new(),
            link_url: None,
            contact: Some("@ehsan".into()),
            accent: "#3B82F6".into(),
            images: vec![Uuid::nil()],
            owner: Owner {
                display_name: "Ehsan".into(),
                avatar: None,
            },
            rented_until: None,
        };
        let value = serde_json::to_value(&doc).unwrap();
        assert_eq!(value["rented_until"], json!(null));
        assert_eq!(value["tile"], json!({ "x": 3, "y": -30 }));
        assert_eq!(
            serde_json::from_value::<ListingDocument>(value).unwrap(),
            doc
        );
    }

    #[test]
    fn schemas_have_titles_and_required_fields() {
        for (name, schema) in json_schemas() {
            assert!(name.starts_with("public/"), "{name}");
            assert!(schema["title"].is_string(), "{name}");
            assert!(schema["required"].as_array().unwrap().len() >= 4, "{name}");
        }
    }
}
