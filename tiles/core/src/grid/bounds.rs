//! World bounds, growth and wrapping (`tiles/docs/grid-and-rendering.md` §2–3).

use std::num::NonZeroU32;

use super::GridError;

/// Wraps any integer `v` into `[min, min + size)`:
/// `min + ((v − min) mod size + size) mod size`, i.e. the Euclidean remainder.
///
/// Computed in `i128`, so no input overflows. The result always fits in `i64` because
/// `min + size − 1 ≤ i32::MAX + u32::MAX`.
pub fn wrap(v: i64, min: i32, size: NonZeroU32) -> i64 {
    let r = (i128::from(v) - i128::from(min)).rem_euclid(i128::from(size.get()));
    // r < size ≤ u32::MAX, so the sum is within i64.
    i64::from(min) + r as i64
}

/// The inclusive world rectangle `[min_x, max_x] × [min_y, max_y]`. Always contains `(0, 0)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldBounds {
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
}

/// One edge of the world, for growth. North is `min_y` (y grows downwards), west is `min_x`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    North,
    East,
    South,
    West,
}

/// Caps on growth, from `[limits.world]` (`tiles/docs/limits.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrowthLimits {
    pub max_width: u32,
    pub max_height: u32,
    pub grow_per_edge_max: u32,
}

impl WorldBounds {
    /// Validated bounds: `min ≤ 0 ≤ max` on both axes, and each side at most `u32::MAX` tiles.
    pub fn new(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> Result<Self, GridError> {
        if min_x > max_x || min_y > max_y {
            return Err(GridError::InvertedBounds);
        }
        if min_x > 0 || max_x < 0 || min_y > 0 || max_y < 0 {
            return Err(GridError::OriginOutside);
        }
        if span(min_x, max_x) > u64::from(u32::MAX) || span(min_y, max_y) > u64::from(u32::MAX) {
            return Err(GridError::TooLarge);
        }
        Ok(Self {
            min_x,
            max_x,
            min_y,
            max_y,
        })
    }

    /// A `width × height` world centred on the origin, within `limits.max_width/max_height`.
    /// For even sizes the extra tile is on the negative side: `16 × 16` is `[-8, 7]²`
    /// (`tiles/docs/published-content.md` §3.1); odd sizes are symmetric (`3 × 3` is `[-1, 1]²`).
    pub fn centred(
        width: NonZeroU32,
        height: NonZeroU32,
        limits: &GrowthLimits,
    ) -> Result<Self, GridError> {
        let (w, h) = (width.get(), height.get());
        if w > limits.max_width || h > limits.max_height {
            return Err(GridError::WorldTooLarge {
                width: w.into(),
                height: h.into(),
                max_width: limits.max_width,
                max_height: limits.max_height,
            });
        }
        let (min_x, max_x) = centred_span(w)?;
        let (min_y, max_y) = centred_span(h)?;
        Self::new(min_x, max_x, min_y, max_y)
    }

    pub fn min_x(&self) -> i32 {
        self.min_x
    }
    pub fn max_x(&self) -> i32 {
        self.max_x
    }
    pub fn min_y(&self) -> i32 {
        self.min_y
    }
    pub fn max_y(&self) -> i32 {
        self.max_y
    }

    /// `W = max_x − min_x + 1`.
    pub fn width(&self) -> NonZeroU32 {
        nonzero_span(self.min_x, self.max_x)
    }

    /// `H = max_y − min_y + 1`.
    pub fn height(&self) -> NonZeroU32 {
        nonzero_span(self.min_y, self.max_y)
    }

    /// Number of tiles, `W × H`.
    pub fn area(&self) -> u64 {
        u64::from(self.width().get()) * u64::from(self.height().get())
    }

    /// Whether `(x, y)` is a canonical tile (inside the bounds).
    pub fn contains(&self, x: i64, y: i64) -> bool {
        (i64::from(self.min_x)..=i64::from(self.max_x)).contains(&x)
            && (i64::from(self.min_y)..=i64::from(self.max_y)).contains(&y)
    }

    /// `wrap(x, min_x, W)`: always in `[min_x, max_x]`.
    pub fn wrap_x(&self, x: i64) -> i32 {
        narrow(wrap(x, self.min_x, self.width()), self.min_x)
    }

    /// `wrap(y, min_y, H)`: always in `[min_y, max_y]`.
    pub fn wrap_y(&self, y: i64) -> i32 {
        narrow(wrap(y, self.min_y, self.height()), self.min_y)
    }

    /// The canonical tile for any world position: `(wrap_x(x), wrap_y(y))`.
    pub fn canonical(&self, x: i64, y: i64) -> (i32, i32) {
        (self.wrap_x(x), self.wrap_y(y))
    }

    /// The tiles up to `steps` away from `(x, y)` (a diagonal is one step), itself first, then nearest
    /// first; each once, also where the world is smaller than that.
    pub fn around(&self, x: i32, y: i32, steps: u32) -> Vec<(i32, i32)> {
        let n = i64::from(steps);
        let mut offsets: Vec<(i64, i64)> = (-n..=n)
            .flat_map(|dy| (-n..=n).map(move |dx| (dx, dy)))
            .collect();
        offsets.sort_by_key(|(dx, dy)| (dx.abs().max(dy.abs()), dx * dx + dy * dy, -dy, -dx));
        let mut seen = std::collections::HashSet::new();
        offsets
            .into_iter()
            .map(|(dx, dy)| self.canonical(i64::from(x) + dx, i64::from(y) + dy))
            .filter(|t| seen.insert(*t))
            .collect()
    }

    /// Grows one edge outwards by `by` tiles (admin only; the world never shrinks).
    pub fn grow(&self, edge: Edge, by: u32, limits: &GrowthLimits) -> Result<Self, GridError> {
        if by == 0 {
            return Err(GridError::ZeroGrowth);
        }
        if by > limits.grow_per_edge_max {
            return Err(GridError::GrowthTooLarge {
                by,
                max: limits.grow_per_edge_max,
            });
        }
        let by = i32::try_from(by).map_err(|_| GridError::Overflow)?;
        let mut next = *self;
        let moved = match edge {
            Edge::North => self.min_y.checked_sub(by).map(|v| next.min_y = v),
            Edge::South => self.max_y.checked_add(by).map(|v| next.max_y = v),
            Edge::West => self.min_x.checked_sub(by).map(|v| next.min_x = v),
            Edge::East => self.max_x.checked_add(by).map(|v| next.max_x = v),
        };
        moved.ok_or(GridError::Overflow)?;
        let (width, height) = (span(next.min_x, next.max_x), span(next.min_y, next.max_y));
        if width > u64::from(limits.max_width) || height > u64::from(limits.max_height) {
            return Err(GridError::WorldTooLarge {
                width,
                height,
                max_width: limits.max_width,
                max_height: limits.max_height,
            });
        }
        Self::new(next.min_x, next.max_x, next.min_y, next.max_y)
    }
}

/// `(min, max)` of `len ≥ 1` tiles around 0: `min = −⌊len / 2⌋`, `max = min + len − 1`.
fn centred_span(len: u32) -> Result<(i32, i32), GridError> {
    let min = -i64::from(len / 2);
    let max = min + i64::from(len) - 1;
    match (i32::try_from(min), i32::try_from(max)) {
        (Ok(min), Ok(max)) => Ok((min, max)),
        _ => Err(GridError::TooLarge),
    }
}

fn span(min: i32, max: i32) -> u64 {
    // Callers guarantee min ≤ max, so this is in 1..=2^32.
    (i64::from(max) - i64::from(min) + 1).unsigned_abs()
}

fn nonzero_span(min: i32, max: i32) -> NonZeroU32 {
    // `new` guarantees 1 ≤ span ≤ u32::MAX; MIN is an unreachable fallback.
    u32::try_from(span(min, max))
        .ok()
        .and_then(NonZeroU32::new)
        .unwrap_or(NonZeroU32::MIN)
}

/// A wrapped value is inside `[min, max]` of valid bounds, so it fits in `i32`.
fn narrow(v: i64, fallback: i32) -> i32 {
    i32::try_from(v).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nz(n: u32) -> NonZeroU32 {
        NonZeroU32::new(n).unwrap()
    }

    fn b(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> WorldBounds {
        WorldBounds::new(min_x, max_x, min_y, max_y).unwrap()
    }

    const LIMITS: GrowthLimits = GrowthLimits {
        max_width: 4096,
        max_height: 4096,
        grow_per_edge_max: 256,
    };

    #[test]
    fn wrap_matches_the_doc_formula() {
        for size in 1..=40u32 {
            for min in -20..=0 {
                for v in -200..=200i64 {
                    let s = i64::from(size);
                    let m = i64::from(min);
                    let doc = m + ((v - m) % s + s) % s;
                    assert_eq!(wrap(v, min, nz(size)), doc, "v={v} min={min} size={size}");
                }
            }
        }
    }

    #[test]
    fn wrap_extremes_do_not_overflow() {
        assert_eq!(wrap(i64::MIN, 0, nz(1)), 0);
        assert_eq!(wrap(i64::MAX, 0, nz(1)), 0);
        assert_eq!(wrap(i64::MAX, i32::MIN, nz(u32::MAX)), {
            let r = (i128::from(i64::MAX) - i128::from(i32::MIN)) % i128::from(u32::MAX);
            i64::from(i32::MIN) + r as i64
        });
        assert_eq!(
            wrap(i64::MIN, -8, nz(16)),
            -8 + (i64::MIN + 8).rem_euclid(16)
        );
        let top = wrap(-1, i32::MIN, nz(u32::MAX));
        assert_eq!(top, -1);
        assert_eq!(
            wrap(i64::from(i32::MIN) - 1, i32::MIN, nz(u32::MAX)),
            i64::from(i32::MAX) - 1
        );
    }

    #[test]
    fn wrap_is_periodic_and_idempotent() {
        for v in -1000..1000i64 {
            let w = wrap(v, -8, nz(17));
            assert!((-8..=8).contains(&w));
            assert_eq!(wrap(v + 17, -8, nz(17)), w);
            assert_eq!(wrap(w, -8, nz(17)), w);
        }
    }

    #[test]
    fn around_is_nearest_first_and_wraps() {
        let world = b(-4, 3, -4, 3);
        let near = world.around(3, 0, 1);
        assert_eq!(near.len(), 9);
        assert_eq!(near[0], (3, 0));
        // Its four neighbours come before the diagonals; below comes first, the right one is over the edge.
        assert_eq!(near[1], (3, 1));
        assert!(near[1..5].contains(&(-4, 0)));
        // Never a tile twice in a small world.
        assert_eq!(b(0, 1, 0, 0).around(0, 0, 3).len(), 2);
    }

    #[test]
    fn bounds_validation() {
        assert_eq!(WorldBounds::new(1, 0, 0, 0), Err(GridError::InvertedBounds));
        assert_eq!(
            WorldBounds::new(0, 0, 0, -1),
            Err(GridError::InvertedBounds)
        );
        assert_eq!(WorldBounds::new(1, 5, 0, 0), Err(GridError::OriginOutside));
        assert_eq!(
            WorldBounds::new(-5, -1, 0, 0),
            Err(GridError::OriginOutside)
        );
        assert_eq!(WorldBounds::new(0, 0, 2, 3), Err(GridError::OriginOutside));
        assert_eq!(
            WorldBounds::new(i32::MIN, i32::MAX, 0, 0),
            Err(GridError::TooLarge)
        );
        let widest = b(i32::MIN + 1, i32::MAX, 0, 0);
        assert_eq!(widest.width().get(), u32::MAX);
        let one = b(0, 0, 0, 0);
        assert_eq!(
            (one.width().get(), one.height().get(), one.area()),
            (1, 1, 1)
        );
        let initial = b(-8, 7, -8, 7);
        assert_eq!((initial.width().get(), initial.area()), (16, 256));
    }

    #[test]
    fn canonical_and_contains() {
        let w = b(-8, 7, -8, 7);
        assert_eq!(w.canonical(0, 0), (0, 0));
        assert_eq!(w.canonical(8, -9), (-8, 7));
        assert_eq!(w.canonical(1000, 3), (1000 - 16 * 63, 3));
        assert_eq!(
            w.canonical(-1_000_000_000_000, 0).0,
            -8 + (-1_000_000_000_000i64 + 8).rem_euclid(16) as i32
        );
        for x in -50..50 {
            for y in -50..50 {
                let (cx, cy) = w.canonical(x, y);
                assert!(w.contains(cx.into(), cy.into()));
                assert_eq!(w.contains(x, y), (cx as i64, cy as i64) == (x, y));
            }
        }
        let widest = b(i32::MIN + 1, i32::MAX, i32::MIN + 1, i32::MAX);
        assert_eq!(widest.wrap_x(i64::from(i32::MIN)), i32::MAX);
        assert_eq!(widest.wrap_y(i64::MAX), {
            let r = (i128::from(i64::MAX) - i128::from(i32::MIN + 1)) % i128::from(u32::MAX);
            (i128::from(i32::MIN + 1) + r) as i32
        });
    }

    #[test]
    fn centred_worlds() {
        let c = |w, h| WorldBounds::centred(nz(w), nz(h), &LIMITS);
        assert_eq!(c(16, 16), Ok(b(-8, 7, -8, 7)));
        assert_eq!(c(64, 64), Ok(b(-32, 31, -32, 31)));
        assert_eq!(c(1, 1), Ok(b(0, 0, 0, 0)));
        assert_eq!(c(3, 2), Ok(b(-1, 1, -1, 0)));
        assert_eq!(c(4096, 4096).map(|w| w.area()), Ok(4096 * 4096));
        for w in 1..=64 {
            let bounds = c(w, 65 - w).unwrap();
            assert_eq!(bounds.width().get(), w);
            assert_eq!(bounds.height().get(), 65 - w);
        }
        assert!(matches!(
            c(4097, 1),
            Err(GridError::WorldTooLarge { width: 4097, .. })
        ));
        assert!(matches!(
            c(1, 4097),
            Err(GridError::WorldTooLarge { height: 4097, .. })
        ));
        let unlimited = GrowthLimits {
            max_width: u32::MAX,
            max_height: u32::MAX,
            grow_per_edge_max: u32::MAX,
        };
        assert_eq!(
            WorldBounds::centred(nz(u32::MAX), nz(1), &unlimited),
            Ok(b(i32::MIN + 1, i32::MAX, 0, 0))
        );
    }

    #[test]
    fn growth_moves_one_edge() {
        let w = b(-8, 8, -8, 8);
        assert_eq!(w.grow(Edge::East, 4, &LIMITS), Ok(b(-8, 12, -8, 8)));
        assert_eq!(w.grow(Edge::West, 6, &LIMITS), Ok(b(-14, 8, -8, 8)));
        assert_eq!(w.grow(Edge::South, 1, &LIMITS), Ok(b(-8, 8, -8, 9)));
        assert_eq!(w.grow(Edge::North, 256, &LIMITS), Ok(b(-8, 8, -264, 8)));
    }

    #[test]
    fn growth_errors() {
        let w = b(-8, 8, -8, 8);
        assert_eq!(w.grow(Edge::East, 0, &LIMITS), Err(GridError::ZeroGrowth));
        assert_eq!(
            w.grow(Edge::East, 257, &LIMITS),
            Err(GridError::GrowthTooLarge { by: 257, max: 256 })
        );
        let wide = b(-2000, 2000, 0, 0);
        assert!(matches!(
            wide.grow(Edge::West, 100, &LIMITS),
            Err(GridError::WorldTooLarge { width: 4101, .. })
        ));
        assert_eq!(
            wide.grow(Edge::West, 95, &LIMITS).map(|g| g.width().get()),
            Ok(4096)
        );
        let unlimited = GrowthLimits {
            max_width: u32::MAX,
            max_height: u32::MAX,
            grow_per_edge_max: u32::MAX,
        };
        let edge = b(0, i32::MAX, 0, 0);
        assert_eq!(
            edge.grow(Edge::East, 1, &unlimited),
            Err(GridError::Overflow)
        );
        assert_eq!(
            b(0, 0, 0, 0).grow(Edge::East, u32::MAX, &unlimited),
            Err(GridError::Overflow)
        );
        let full = b(i32::MIN + 1, i32::MAX, 0, 0);
        assert!(matches!(
            full.grow(Edge::West, 1, &unlimited),
            Err(GridError::WorldTooLarge { .. })
        ));
    }
}
