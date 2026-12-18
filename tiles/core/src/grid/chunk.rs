//! Chunks on the absolute grid and the chunks to draw for a viewport, with wrapping
//! (`tiles/docs/grid-and-rendering.md` §5 and §7, `tiles/docs/published-content.md` §2–3).

use std::fmt;

use super::{GridError, WorldBounds, parse_i32};

/// Tiles per chunk edge. Fixed by design (`tiles/docs/limits.md` §5), deliberately not configurable.
pub const CHUNK_SIZE: i32 = 32;

/// Chunk coordinates `(cx, cy)` of a chunk of [`CHUNK_SIZE`] × [`CHUNK_SIZE`] tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChunkCoord {
    pub cx: i32,
    pub cy: i32,
}

/// The chunk containing tile `(x, y)`: `(floor(x / 32), floor(y / 32))`, so negatives work.
pub fn chunk_of(x: i32, y: i32) -> ChunkCoord {
    ChunkCoord {
        cx: x.div_euclid(CHUNK_SIZE),
        cy: y.div_euclid(CHUNK_SIZE),
    }
}

/// Position of tile `(x, y)` inside its chunk: `(x mod 32, y mod 32)`, each in `0..32`.
pub fn tile_in_chunk(x: i32, y: i32) -> (i32, i32) {
    (x.rem_euclid(CHUNK_SIZE), y.rem_euclid(CHUNK_SIZE))
}

impl ChunkCoord {
    /// The tiles this chunk covers: `[32·cx, 32·cx + 31] × [32·cy, 32·cy + 31]`.
    pub fn tiles(&self) -> TileRange {
        let size = i64::from(CHUNK_SIZE);
        let (x0, y0) = (i64::from(self.cx) * size, i64::from(self.cy) * size);
        TileRange {
            x0,
            y0,
            x1: x0 + size - 1,
            y1: y0 + size - 1,
        }
    }

    /// Key in `world.json`'s `chunks` map: `"{cx},{cy}"`, e.g. `"0,-1"`.
    pub fn key(&self) -> String {
        format!("{},{}", self.cx, self.cy)
    }

    /// Parses a `world.json` chunk key (`"{cx},{cy}"`, same integer rules as deep links).
    pub fn parse_key(key: &str) -> Result<Self, GridError> {
        let invalid = || GridError::InvalidChunkKey(key.to_owned());
        let (cx, cy) = key.split_once(',').ok_or_else(invalid)?;
        Ok(Self {
            cx: parse_i32(cx).ok_or_else(invalid)?,
            cy: parse_i32(cy).ok_or_else(invalid)?,
        })
    }

    /// Bucket key of version `version` of this chunk: `c/{cx}_{cy}/v{version}.json`.
    pub fn object_key(&self, version: u64) -> String {
        format!("c/{}_{}/v{version}.json", self.cx, self.cy)
    }
}

impl fmt::Display for ChunkCoord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{},{}", self.cx, self.cy)
    }
}

/// An inclusive rectangle of tiles `[x0, x1] × [y0, y1]`; empty when `x0 > x1` or `y0 > y1`.
/// Coordinates are `i64` because world positions are unbounded (the camera is not wrapped).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileRange {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

impl TileRange {
    pub fn is_empty(&self) -> bool {
        self.x0 > self.x1 || self.y0 > self.y1
    }
}

/// One chunk to draw: the canonical chunk `chunk`, drawn at world copy `copy` = `(i, j)`, i.e.
/// translated by `offset` = `(i·W, j·H)` world units. `tiles` is the visible part of the chunk, in
/// canonical coordinates (`chunk ∩ world ∩ (view − offset)`); it is never empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkDraw {
    pub copy: (i64, i64),
    pub offset: (i64, i64),
    pub chunk: ChunkCoord,
    pub tiles: TileRange,
}

/// The part of one axis of the view that falls in one world copy and one chunk column/row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AxisSpan {
    copy: i64,
    offset: i64,
    chunk: i32,
    t0: i32,
    t1: i32,
}

/// Every chunk to draw for the visible tile rectangle `view` (in unwrapped world coordinates), with
/// the world copy it belongs to (§7 "Wrapping as world copies").
///
/// Order is deterministic: by `copy.1`, then `chunk.cy`, then `copy.0`, then `chunk.cx`, all
/// ascending (row-major: rows of copies, rows of chunks, then left to right). Every tile of `view`
/// is covered by exactly one entry: tile `(x, y)` of the view appears as canonical tile
/// `(x − offset.0, y − offset.1)` in exactly one `tiles` range.
///
/// The caller bounds `view`; with the zoom-out limit it spans at most two copies per axis.
pub fn visible_chunks(bounds: &WorldBounds, view: TileRange) -> Result<Vec<ChunkDraw>, GridError> {
    if view.is_empty() {
        return Ok(Vec::new());
    }
    let xs = axis_spans(view.x0, view.x1, bounds.min_x(), bounds.max_x())?;
    let ys = axis_spans(view.y0, view.y1, bounds.min_y(), bounds.max_y())?;
    let mut out = Vec::with_capacity(xs.len() * ys.len());
    for y in &ys {
        for x in &xs {
            out.push(ChunkDraw {
                copy: (x.copy, y.copy),
                offset: (x.offset, y.offset),
                chunk: ChunkCoord {
                    cx: x.chunk,
                    cy: y.chunk,
                },
                tiles: TileRange {
                    x0: x.t0.into(),
                    y0: y.t0.into(),
                    x1: x.t1.into(),
                    y1: y.t1.into(),
                },
            });
        }
    }
    Ok(out)
}

/// Splits `[v0, v1]` (non-empty) into per-copy, per-chunk spans of the world axis `[min, max]`.
fn axis_spans(v0: i64, v1: i64, min: i32, max: i32) -> Result<Vec<AxisSpan>, GridError> {
    let (min, max) = (i128::from(min), i128::from(max));
    let size = max - min + 1;
    let chunk = i128::from(CHUNK_SIZE);
    let first = (i128::from(v0) - min).div_euclid(size);
    let last = (i128::from(v1) - min).div_euclid(size);
    let mut out = Vec::new();
    for copy in first..=last {
        let offset = copy * size;
        let a0 = (i128::from(v0) - offset).max(min);
        let a1 = (i128::from(v1) - offset).min(max);
        for c in a0.div_euclid(chunk)..=a1.div_euclid(chunk) {
            out.push(AxisSpan {
                copy: narrow(copy)?,
                offset: narrow(offset)?,
                chunk: narrow(c)?,
                t0: narrow(a0.max(c * chunk))?,
                t1: narrow(a1.min(c * chunk + chunk - 1))?,
            });
        }
    }
    Ok(out)
}

fn narrow<T: TryFrom<i128>>(v: i128) -> Result<T, GridError> {
    T::try_from(v).map_err(|_| GridError::Overflow)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn b(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> WorldBounds {
        WorldBounds::new(min_x, max_x, min_y, max_y).unwrap()
    }

    fn r(x0: i64, y0: i64, x1: i64, y1: i64) -> TileRange {
        TileRange { x0, y0, x1, y1 }
    }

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
        assert_eq!(tile_in_chunk(3, -30), (3, 2));
        assert_eq!(tile_in_chunk(-1, -32), (31, 0));
        assert_eq!(tile_in_chunk(-33, 32), (31, 0));
    }

    #[test]
    fn extremes_do_not_overflow() {
        assert_eq!(chunk_of(i32::MIN, i32::MAX).cx, i32::MIN / CHUNK_SIZE);
        assert_eq!(chunk_of(i32::MIN, i32::MAX).cy, i32::MAX / CHUNK_SIZE);
        assert_eq!(tile_in_chunk(i32::MIN, i32::MAX), (0, 31));
        let top = chunk_of(i32::MAX, i32::MAX).tiles();
        assert_eq!(top.x1, i64::from(i32::MAX));
        let bottom = chunk_of(i32::MIN, i32::MIN).tiles();
        assert_eq!(bottom.x0, i64::from(i32::MIN));
    }

    #[test]
    fn chunk_and_local_reassemble_the_tile() {
        for x in -100..100 {
            let c = chunk_of(x, -x);
            let (lx, ly) = tile_in_chunk(x, -x);
            assert!((0..CHUNK_SIZE).contains(&lx) && (0..CHUNK_SIZE).contains(&ly));
            assert_eq!(c.cx * CHUNK_SIZE + lx, x);
            assert_eq!(c.cy * CHUNK_SIZE + ly, -x);
            let t = c.tiles();
            assert!((t.x0..=t.x1).contains(&i64::from(x)));
        }
    }

    #[test]
    fn keys_and_object_keys() {
        let c = ChunkCoord { cx: 0, cy: -1 };
        assert_eq!(c.key(), "0,-1");
        assert_eq!(c.to_string(), "0,-1");
        assert_eq!(c.object_key(42), "c/0_-1/v42.json");
        assert_eq!(ChunkCoord::parse_key("0,-1"), Ok(c));
        assert_eq!(ChunkCoord::parse_key("-0,-01"), Ok(c));
        for bad in [
            "",
            "0",
            "0,",
            ",0",
            "0,1,2",
            "0;1",
            " 0,1",
            "0, 1",
            "a,b",
            "0,2147483648",
        ] {
            assert_eq!(
                ChunkCoord::parse_key(bad),
                Err(GridError::InvalidChunkKey(bad.to_owned()))
            );
        }
        let extreme = ChunkCoord {
            cx: i32::MIN,
            cy: i32::MAX,
        };
        assert_eq!(ChunkCoord::parse_key(&extreme.key()), Ok(extreme));
    }

    #[test]
    fn initial_world_at_home() {
        // [-8..7]² viewed exactly: chunks (-1,-1), (0,-1), (-1,0), (0,0), one copy.
        let draws = visible_chunks(&b(-8, 7, -8, 7), r(-8, -8, 7, 7)).unwrap();
        let chunks: Vec<_> = draws.iter().map(|d| (d.chunk.cx, d.chunk.cy)).collect();
        assert_eq!(chunks, vec![(-1, -1), (0, -1), (-1, 0), (0, 0)]);
        assert!(draws.iter().all(|d| d.copy == (0, 0) && d.offset == (0, 0)));
        assert_eq!(draws[0].tiles, r(-8, -8, -1, -1));
        assert_eq!(draws[3].tiles, r(0, 0, 7, 7));
    }

    #[test]
    fn seam_crossing_uses_two_copies() {
        let w = b(-8, 7, -8, 7);
        let draws = visible_chunks(&w, r(5, 0, 10, 0)).unwrap();
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0].copy, (0, 0));
        assert_eq!(draws[0].tiles, r(5, 0, 7, 0));
        assert_eq!(draws[1].copy, (1, 0));
        assert_eq!(draws[1].offset, (16, 0));
        assert_eq!(draws[1].chunk, ChunkCoord { cx: -1, cy: 0 });
        assert_eq!(draws[1].tiles, r(-8, 0, -6, 0));
    }

    #[test]
    fn empty_view_draws_nothing() {
        assert!(
            visible_chunks(&b(0, 0, 0, 0), r(1, 0, 0, 0))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn far_views_do_not_overflow() {
        let w = b(-8, 7, -8, 7);
        let draws = visible_chunks(
            &w,
            r(
                i64::MAX - 103,
                i64::MIN + 100,
                i64::MAX - 100,
                i64::MIN + 102,
            ),
        )
        .unwrap();
        assert!(!draws.is_empty());
        let total: i64 = draws
            .iter()
            .map(|d| (d.tiles.x1 - d.tiles.x0 + 1) * (d.tiles.y1 - d.tiles.y0 + 1))
            .sum();
        assert_eq!(total, 12);
    }

    /// Brute force: every view tile is covered exactly once, at the right canonical tile.
    #[test]
    fn every_view_tile_is_covered_exactly_once() {
        let worlds = [
            b(0, 0, 0, 0),
            b(-1, 0, 0, 1),
            b(-8, 7, -8, 7),
            b(-8, 8, -3, 0),
            b(-40, 33, -1, 64),
        ];
        let views = [
            r(0, 0, 0, 0),
            r(-3, -2, 4, 5),
            r(-70, -70, -20, -40),
            r(30, 31, 100, 33),
            r(-100, 60, 100, 70),
        ];
        for w in &worlds {
            for v in &views {
                let draws = visible_chunks(w, *v).unwrap();
                let mut seen: HashMap<(i64, i64), usize> = HashMap::new();
                let mut previous = None;
                for d in &draws {
                    let key = (d.copy.1, d.chunk.cy, d.copy.0, d.chunk.cx);
                    assert!(previous < Some(key), "order");
                    previous = Some(key);
                    assert_eq!(d.offset.0, d.copy.0 * i64::from(w.width().get()));
                    assert_eq!(d.offset.1, d.copy.1 * i64::from(w.height().get()));
                    assert!(!d.tiles.is_empty());
                    let ct = d.chunk.tiles();
                    for x in d.tiles.x0..=d.tiles.x1 {
                        for y in d.tiles.y0..=d.tiles.y1 {
                            assert!(w.contains(x, y));
                            assert!((ct.x0..=ct.x1).contains(&x) && (ct.y0..=ct.y1).contains(&y));
                            *seen.entry((x + d.offset.0, y + d.offset.1)).or_default() += 1;
                        }
                    }
                }
                let expected = (v.x1 - v.x0 + 1) * (v.y1 - v.y0 + 1);
                assert_eq!(seen.len() as i64, expected);
                assert!(seen.values().all(|&n| n == 1));
                for (x, y) in seen.keys() {
                    assert!((v.x0..=v.x1).contains(x) && (v.y0..=v.y1).contains(y));
                }
            }
        }
    }
}
