//! Level-of-detail selection with hysteresis (`tiles/docs/grid-and-rendering.md` §6).

use super::GridError;

/// LOD constants from `/v1/config`: `grid.lod_thresholds_px` (boundaries between consecutive
/// levels, in physical pixels) and `grid.lod_hysteresis_percent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LodParams {
    thresholds_px: Vec<u32>,
    hysteresis_percent: u32,
}

impl LodParams {
    /// Thresholds must be non-empty, positive, strictly increasing and fewer than 256; hysteresis
    /// must be below 100 %.
    pub fn new(thresholds_px: Vec<u32>, hysteresis_percent: u32) -> Result<Self, GridError> {
        if thresholds_px.is_empty()
            || thresholds_px.len() > usize::from(u8::MAX)
            || thresholds_px[0] == 0
            || thresholds_px.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(GridError::InvalidLodThresholds);
        }
        if hysteresis_percent >= 100 {
            return Err(GridError::InvalidLodHysteresis);
        }
        Ok(Self {
            thresholds_px,
            hysteresis_percent,
        })
    }

    pub fn thresholds_px(&self) -> &[u32] {
        &self.thresholds_px
    }

    pub fn hysteresis_percent(&self) -> u32 {
        self.hysteresis_percent
    }

    /// The highest level, `thresholds_px.len()` (L3 with the default three thresholds).
    pub fn max_level(&self) -> u8 {
        // `new` caps the length at 255.
        u8::try_from(self.thresholds_px.len()).unwrap_or(u8::MAX)
    }

    /// `p` at or above which level `i` moves up to `i + 1`: `(t_i × (100 + h)) / 100`, where the
    /// product is exact integer arithmetic and the division is one `f64` division.
    pub fn up_px(&self, i: usize) -> f64 {
        self.scaled(i, 100 + u64::from(self.hysteresis_percent))
    }

    /// `p` below which level `i + 1` moves down to `i`: `(t_i × (100 − h)) / 100`, computed like
    /// [`Self::up_px`].
    pub fn down_px(&self, i: usize) -> f64 {
        self.scaled(i, 100 - u64::from(self.hysteresis_percent))
    }

    fn scaled(&self, i: usize, factor: u64) -> f64 {
        let t = self.thresholds_px.get(i).copied().unwrap_or(u32::MAX);
        // At most u32::MAX × 199 < 2^53, so the conversion to f64 is exact.
        (u64::from(t) * factor) as f64 / 100.0
    }
}

/// The level to draw at on-screen tile size `p = s × devicePixelRatio` physical pixels.
///
/// - `current == None` (first frame): the plain thresholds, i.e. the number of `t_i` with `p ≥ t_i`.
/// - Otherwise, starting from `current` (clamped to the highest level): while not at the top and
///   `p ≥ up_px(level)`, go up one level; then, while above L0 and `p < down_px(level − 1)`, go
///   down one level. Several levels may change in one call (fast zoom).
///
/// A NaN `p` keeps the current level (L0 on the first frame).
pub fn select_lod(p: f64, current: Option<u8>, params: &LodParams) -> u8 {
    let top = params.max_level();
    let Some(current) = current else {
        let above = params
            .thresholds_px
            .iter()
            .filter(|&&t| p >= f64::from(t))
            .count();
        return u8::try_from(above).unwrap_or(top);
    };
    let mut level = current.min(top);
    while level < top && p >= params.up_px(usize::from(level)) {
        level += 1;
    }
    while level > 0 && p < params.down_px(usize::from(level - 1)) {
        level -= 1;
    }
    level
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> LodParams {
        LodParams::new(vec![24, 96, 384], 10).unwrap()
    }

    #[test]
    fn validation() {
        assert_eq!(
            LodParams::new(vec![], 10),
            Err(GridError::InvalidLodThresholds)
        );
        assert_eq!(
            LodParams::new(vec![0, 5], 10),
            Err(GridError::InvalidLodThresholds)
        );
        assert_eq!(
            LodParams::new(vec![5, 5], 10),
            Err(GridError::InvalidLodThresholds)
        );
        assert_eq!(
            LodParams::new(vec![9, 5], 10),
            Err(GridError::InvalidLodThresholds)
        );
        assert_eq!(
            LodParams::new((1..=256).collect(), 10),
            Err(GridError::InvalidLodThresholds)
        );
        assert_eq!(
            LodParams::new(vec![24], 100),
            Err(GridError::InvalidLodHysteresis)
        );
        let p = LodParams::new((1..=255).collect(), 99).unwrap();
        assert_eq!(p.max_level(), 255);
        assert_eq!(p.hysteresis_percent(), 99);
        assert_eq!(defaults().thresholds_px(), &[24, 96, 384]);
    }

    #[test]
    fn thresholds_with_hysteresis() {
        let p = defaults();
        assert_eq!((p.up_px(0), p.down_px(0)), (26.4, 21.6));
        assert_eq!((p.up_px(1), p.down_px(1)), (105.6, 86.4));
        assert_eq!((p.up_px(2), p.down_px(2)), (422.4, 345.6));
        let flat = LodParams::new(vec![24, 96], 0).unwrap();
        assert_eq!((flat.up_px(0), flat.down_px(0)), (24.0, 24.0));
    }

    #[test]
    fn first_frame_uses_plain_thresholds() {
        let p = defaults();
        for (px, lod) in [
            (0.0, 0),
            (23.999, 0),
            (24.0, 1),
            (95.9, 1),
            (96.0, 2),
            (383.0, 2),
            (384.0, 3),
            (1e9, 3),
            (f64::NAN, 0),
        ] {
            assert_eq!(select_lod(px, None, &p), lod, "{px}");
        }
    }

    #[test]
    fn hysteresis_up_and_down() {
        let p = defaults();
        // Inside the band around 24 the level sticks.
        assert_eq!(select_lod(25.0, Some(0), &p), 0);
        assert_eq!(select_lod(26.4, Some(0), &p), 1);
        assert_eq!(select_lod(22.0, Some(1), &p), 1);
        assert_eq!(select_lod(21.6, Some(1), &p), 1);
        assert_eq!(select_lod(21.59, Some(1), &p), 0);
        // Multi-level jumps.
        assert_eq!(select_lod(500.0, Some(0), &p), 3);
        assert_eq!(select_lod(100.0, Some(0), &p), 1);
        assert_eq!(select_lod(10.0, Some(3), &p), 0);
        assert_eq!(select_lod(90.0, Some(3), &p), 2);
        // Out-of-range current is clamped; NaN keeps the level.
        assert_eq!(select_lod(400.0, Some(9), &p), 3);
        assert_eq!(select_lod(f64::NAN, Some(2), &p), 2);
    }

    #[test]
    fn stable_under_repetition() {
        let p = defaults();
        let mut level = None;
        let mut px = 1.0;
        while px < 2000.0 {
            let l = select_lod(px, level, &p);
            assert_eq!(select_lod(px, Some(l), &p), l, "{px}");
            level = Some(l);
            px *= 1.01;
        }
        while px > 1.0 {
            let l = select_lod(px, level, &p);
            assert_eq!(select_lod(px, Some(l), &p), l, "{px}");
            level = Some(l);
            px /= 1.01;
        }
    }
}
