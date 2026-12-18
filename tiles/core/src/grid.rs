//! Grid maths shared by the server and every client: world bounds and growth, wrapping (torus),
//! chunks, the chunks to draw for a viewport, camera maths, zoom limits, level of detail and deep links.
//!
//! The spec is `tiles/docs/grid-and-rendering.md`. Clients re-implement this module and must agree with
//! it exactly; `contracts/grid_vectors.json` (generated from this code) is the conformance suite.
//!
//! Integers are used wherever possible. Where floats are unavoidable (camera, zoom, LOD) each function
//! documents the exact IEEE-754 double operations, in order, so TypeScript and Swift produce
//! bit-identical results.

mod bounds;
mod camera;
mod chunk;
mod deep_link;
mod lod;

pub use bounds::{Edge, GrowthLimits, WorldBounds, wrap};
pub use camera::{
    Camera, Viewport, WorldRect, ZoomLimits, ZoomParams, canonical_camera, hit_test,
    needs_recentre, visible_tile_range, visible_world_rect, zoom_at, zoom_limits,
};
pub use chunk::{
    CHUNK_SIZE, ChunkCoord, ChunkDraw, TileRange, chunk_of, tile_in_chunk, visible_chunks,
};
pub use deep_link::{
    DeepLink, DeepLinkError, MAX_DEEP_LINK_ZOOM_DP, format_deep_link, parse_deep_link,
};
pub use lod::{LodParams, select_lod};

use thiserror::Error;

/// Errors from grid operations. Every variant is a caller error or an out-of-range input.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GridError {
    #[error("world bounds are inverted (min greater than max)")]
    InvertedBounds,
    #[error("world bounds must contain the origin (0, 0)")]
    OriginOutside,
    #[error("world is wider or taller than {} tiles", u32::MAX)]
    TooLarge,
    #[error("growth must be at least one tile")]
    ZeroGrowth,
    #[error("growth of {by} tiles exceeds the per-edge maximum of {max}")]
    GrowthTooLarge { by: u32, max: u32 },
    #[error("grown world would be {width} × {height}, beyond the {max_width} × {max_height} limit")]
    WorldTooLarge {
        width: u64,
        height: u64,
        max_width: u32,
        max_height: u32,
    },
    #[error("coordinate arithmetic overflowed")]
    Overflow,
    #[error("LOD thresholds must be non-empty, positive and strictly increasing")]
    InvalidLodThresholds,
    #[error("LOD hysteresis must be below 100 %")]
    InvalidLodHysteresis,
    #[error("zoom-in limit must be in 1..=100 % of the shorter viewport side")]
    InvalidZoomPercent,
    #[error("invalid chunk key {0:?}")]
    InvalidChunkKey(String),
}

/// Parses one signed decimal integer as used in deep links and chunk keys: an optional `-`, then one
/// or more ASCII digits (leading zeros allowed, `-0` is 0), and the value must fit in `i32`.
pub(crate) fn parse_i32(text: &str) -> Option<i32> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut value: i64 = 0;
    for b in digits.bytes() {
        value = value.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        if value > i64::from(i32::MAX) + 1 {
            return None;
        }
    }
    i32::try_from(if negative { -value } else { value }).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_i32_accepts_plain_integers() {
        assert_eq!(parse_i32("0"), Some(0));
        assert_eq!(parse_i32("-0"), Some(0));
        assert_eq!(parse_i32("007"), Some(7));
        assert_eq!(parse_i32("-12"), Some(-12));
        assert_eq!(parse_i32("2147483647"), Some(i32::MAX));
        assert_eq!(parse_i32("-2147483648"), Some(i32::MIN));
        assert_eq!(parse_i32("0000000000000000000000001"), Some(1));
    }

    #[test]
    fn parse_i32_rejects_everything_else() {
        for bad in [
            "",
            "-",
            "+1",
            " 1",
            "1 ",
            "1.0",
            "1e3",
            "--1",
            "0x10",
            "2147483648",
            "-2147483649",
            "99999999999999999999999",
            "١٢",
        ] {
            assert_eq!(parse_i32(bad), None, "{bad:?}");
        }
    }
}
