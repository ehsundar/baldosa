//! Grid maths: chunks (and, from M1, wrapping, canonical coordinates and zoom limits).
//!
//! See `docs/03-grid-and-rendering.md`. Chunks are aligned to the absolute grid, so growing the world
//! never re-shuffles existing chunks.

/// Tiles per chunk edge. Fixed by design (`docs/14-limits.md` §5), deliberately not configurable.
pub const CHUNK_SIZE: i32 = 32;

/// Chunk coordinates `(cx, cy)` of a chunk of [`CHUNK_SIZE`] × [`CHUNK_SIZE`] tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkCoord {
    pub cx: i32,
    pub cy: i32,
}

/// The chunk containing tile `(x, y)`, using floor division so negative coordinates work.
pub fn chunk_of(x: i32, y: i32) -> ChunkCoord {
    ChunkCoord {
        cx: x.div_euclid(CHUNK_SIZE),
        cy: y.div_euclid(CHUNK_SIZE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_is_in_chunk_zero() {
        assert_eq!(chunk_of(0, 0), ChunkCoord { cx: 0, cy: 0 });
    }

    #[test]
    fn chunk_edges_positive() {
        assert_eq!(chunk_of(31, 31), ChunkCoord { cx: 0, cy: 0 });
        assert_eq!(chunk_of(32, 63), ChunkCoord { cx: 1, cy: 1 });
        assert_eq!(chunk_of(64, 0), ChunkCoord { cx: 2, cy: 0 });
    }

    #[test]
    fn negative_coordinates_floor() {
        assert_eq!(chunk_of(-1, -1), ChunkCoord { cx: -1, cy: -1 });
        assert_eq!(chunk_of(-32, -33), ChunkCoord { cx: -1, cy: -2 });
        assert_eq!(chunk_of(3, -30), ChunkCoord { cx: 0, cy: -1 });
    }

    #[test]
    fn extremes_do_not_overflow() {
        assert_eq!(chunk_of(i32::MIN, i32::MAX).cx, i32::MIN / CHUNK_SIZE);
        assert_eq!(chunk_of(i32::MIN, i32::MAX).cy, i32::MAX / CHUNK_SIZE);
    }
}
