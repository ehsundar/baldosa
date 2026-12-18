//! Camera maths: visible area, hit testing, zoom around a point, zoom limits and re-centring
//! (`tiles/docs/grid-and-rendering.md` §3, §4, §7).
//!
//! Everything here is IEEE-754 binary64 (`f64` / JS `number` / Swift `Double`). Each function spells
//! out its operations in evaluation order; clients must use exactly those operations (no fused
//! multiply-add, no algebraic rearrangement) so results are bit-identical.

use super::{GridError, TileRange, WorldBounds};

/// Camera: the world position `(x, y)` at the centre of the viewport, and `scale` = `s`, the
/// on-screen size of one tile in dp. Positions are unbounded (not wrapped).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

/// Viewport size `Vw × Vh` in dp (CSS px on the web, points on iOS). Both positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
}

/// A rectangle in world units, `[left, right) × [top, bottom)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// The visible world rectangle:
///
/// ```text
/// half_w = Vw / (2 × s)        half_h = Vh / (2 × s)
/// left   = x − half_w          right  = x + half_w
/// top    = y − half_h          bottom = y + half_h
/// ```
pub fn visible_world_rect(camera: Camera, viewport: Viewport) -> WorldRect {
    let half_w = viewport.width / (2.0 * camera.scale);
    let half_h = viewport.height / (2.0 * camera.scale);
    WorldRect {
        left: camera.x - half_w,
        top: camera.y - half_h,
        right: camera.x + half_w,
        bottom: camera.y + half_h,
    }
}

/// Tiles intersecting the visible rectangle (unwrapped): `x0 = floor(left)`, `x1 = ceil(right) − 1`,
/// `y0 = floor(top)`, `y1 = ceil(bottom) − 1`. Feed this to [`super::visible_chunks`].
pub fn visible_tile_range(camera: Camera, viewport: Viewport) -> TileRange {
    let r = visible_world_rect(camera, viewport);
    TileRange {
        x0: to_i64(r.left.floor()),
        y0: to_i64(r.top.floor()),
        x1: to_i64(r.right.ceil()).saturating_sub(1),
        y1: to_i64(r.bottom.ceil()).saturating_sub(1),
    }
}

/// The canonical tile under screen point `(sx, sy)` (dp from the viewport's top-left corner):
///
/// ```text
/// world_x = x + (sx − Vw / 2) / s
/// world_y = y + (sy − Vh / 2) / s
/// tile    = canonical(floor(world_x), floor(world_y))
/// ```
///
/// Returns `((world_x, world_y), tile)`.
pub fn hit_test(
    camera: Camera,
    viewport: Viewport,
    bounds: &WorldBounds,
    sx: f64,
    sy: f64,
) -> ((f64, f64), (i32, i32)) {
    let wx = screen_to_world(camera.x, viewport.width, camera.scale, sx);
    let wy = screen_to_world(camera.y, viewport.height, camera.scale, sy);
    let tile = bounds.canonical(to_i64(wx.floor()), to_i64(wy.floor()));
    ((wx, wy), tile)
}

/// Zooms to `new_scale` keeping the world point under the focal point `(fx, fy)` fixed:
///
/// ```text
/// world_x = x + (fx − Vw / 2) / s            (as in hit_test)
/// x'      = world_x − (fx − Vw / 2) / s'
/// ```
///
/// and likewise for `y`. `new_scale` is used as given; clamp it with [`ZoomLimits::clamp`] first.
pub fn zoom_at(camera: Camera, viewport: Viewport, fx: f64, fy: f64, new_scale: f64) -> Camera {
    let wx = screen_to_world(camera.x, viewport.width, camera.scale, fx);
    let wy = screen_to_world(camera.y, viewport.height, camera.scale, fy);
    Camera {
        x: wx - (fx - viewport.width / 2.0) / new_scale,
        y: wy - (fy - viewport.height / 2.0) / new_scale,
        scale: new_scale,
    }
}

fn screen_to_world(centre: f64, extent: f64, scale: f64, screen: f64) -> f64 {
    centre + (screen - extent / 2.0) / scale
}

/// Whether the camera has strayed more than one world size from the origin on either axis
/// (`|x| > W` or `|y| > H`), so the client should re-centre it with [`canonical_camera`].
pub fn needs_recentre(camera: Camera, bounds: &WorldBounds) -> bool {
    camera.x.abs() > f64::from(bounds.width().get())
        || camera.y.abs() > f64::from(bounds.height().get())
}

/// Moves the camera by whole world sizes into the world rectangle (invisible to the user):
///
/// ```text
/// x' = x − floor((x − min_x) / W) × W
/// y' = y − floor((y − min_y) / H) × H
/// ```
///
/// Used when [`needs_recentre`] says so and whenever a new world version arrives. The result lies in
/// `[min_x, max_x + 1]` (the upper end only through rounding); the scale is unchanged.
pub fn canonical_camera(camera: Camera, bounds: &WorldBounds) -> Camera {
    let w = f64::from(bounds.width().get());
    let h = f64::from(bounds.height().get());
    Camera {
        x: camera.x - ((camera.x - f64::from(bounds.min_x())) / w).floor() * w,
        y: camera.y - ((camera.y - f64::from(bounds.min_y())) / h).floor() * h,
        scale: camera.scale,
    }
}

/// Zoom constants from `/v1/config`: `grid.zoom_out_floor_dp` (`S_FLOOR`) and
/// `grid.zoom_in_max_viewport_percent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoomParams {
    floor_dp: u32,
    max_viewport_percent: u32,
}

impl ZoomParams {
    /// `max_viewport_percent` must be in `1..=100`.
    pub fn new(floor_dp: u32, max_viewport_percent: u32) -> Result<Self, GridError> {
        if !(1..=100).contains(&max_viewport_percent) {
            return Err(GridError::InvalidZoomPercent);
        }
        Ok(Self {
            floor_dp,
            max_viewport_percent,
        })
    }

    pub fn floor_dp(&self) -> u32 {
        self.floor_dp
    }

    pub fn max_viewport_percent(&self) -> u32 {
        self.max_viewport_percent
    }
}

/// The allowed range of `s` (dp per tile), `min ≤ max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomLimits {
    pub min: f64,
    pub max: f64,
}

impl ZoomLimits {
    /// `min(max(s, min), max)`.
    pub fn clamp(&self, s: f64) -> f64 {
        s.max(self.min).min(self.max)
    }
}

/// Zoom limits (§4):
///
/// ```text
/// s_min = max(max(S_FLOOR, Vw / W), Vh / H)
/// s_max = (min(Vw, Vh) × P) / 100            P = zoom_in_max_viewport_percent
/// if s_max < s_min: s_max = s_min
/// ```
///
/// The last rule keeps "never more than one world on screen" when the world is so small (e.g. one
/// tile wide) that the zoom-in limit would otherwise sit below the zoom-out limit.
pub fn zoom_limits(viewport: Viewport, bounds: &WorldBounds, params: ZoomParams) -> ZoomLimits {
    let w = f64::from(bounds.width().get());
    let h = f64::from(bounds.height().get());
    let min = f64::from(params.floor_dp)
        .max(viewport.width / w)
        .max(viewport.height / h);
    let max =
        (viewport.width.min(viewport.height) * f64::from(params.max_viewport_percent)) / 100.0;
    ZoomLimits {
        min,
        max: if max < min { min } else { max },
    }
}

/// `f64` to `i64`, saturating (NaN becomes 0). Only finite, in-range values occur in practice.
fn to_i64(v: f64) -> i64 {
    v as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(min_x: i32, max_x: i32, min_y: i32, max_y: i32) -> WorldBounds {
        WorldBounds::new(min_x, max_x, min_y, max_y).unwrap()
    }

    const PHONE: Viewport = Viewport {
        width: 400.0,
        height: 800.0,
    };

    fn cam(x: f64, y: f64, scale: f64) -> Camera {
        Camera { x, y, scale }
    }

    #[test]
    fn visible_rect_and_tiles() {
        let r = visible_world_rect(cam(0.0, 0.0, 25.0), PHONE);
        assert_eq!((r.left, r.right, r.top, r.bottom), (-8.0, 8.0, -16.0, 16.0));
        let t = visible_tile_range(cam(0.0, 0.0, 25.0), PHONE);
        assert_eq!(
            t,
            TileRange {
                x0: -8,
                y0: -16,
                x1: 7,
                y1: 15
            }
        );
        let t = visible_tile_range(cam(0.5, 0.25, 25.0), PHONE);
        assert_eq!(
            t,
            TileRange {
                x0: -8,
                y0: -16,
                x1: 8,
                y1: 16
            }
        );
        let t = visible_tile_range(cam(-0.5, -0.5, 400.0), PHONE);
        assert_eq!(
            t,
            TileRange {
                x0: -1,
                y0: -2,
                x1: -1,
                y1: 0
            }
        );
    }

    #[test]
    fn hit_testing() {
        let w = b(-8, 7, -8, 7);
        let c = cam(0.0, 0.0, 25.0);
        assert_eq!(hit_test(c, PHONE, &w, 200.0, 400.0), ((0.0, 0.0), (0, 0)));
        assert_eq!(hit_test(c, PHONE, &w, 199.9, 399.9).1, (-1, -1));
        assert_eq!(hit_test(c, PHONE, &w, 0.0, 0.0), ((-8.0, -16.0), (-8, 0)));
        let far = cam(16_000.5, -32.5, 25.0);
        assert_eq!(hit_test(far, PHONE, &w, 200.0, 400.0).1, (0, -1));
    }

    #[test]
    fn zoom_keeps_focal_point() {
        let w = b(-8, 7, -8, 7);
        let c = cam(1.25, -3.5, 30.0);
        let z = zoom_at(c, PHONE, 120.0, 610.0, 60.0);
        assert_eq!(z.scale, 60.0);
        let before = hit_test(c, PHONE, &w, 120.0, 610.0).0;
        let after = hit_test(z, PHONE, &w, 120.0, 610.0).0;
        assert!((before.0 - after.0).abs() < 1e-12 && (before.1 - after.1).abs() < 1e-12);
        // Zooming at the centre does not move the camera.
        let z = zoom_at(c, PHONE, 200.0, 400.0, 90.0);
        assert_eq!((z.x, z.y), (c.x, c.y));
    }

    #[test]
    fn zoom_limits_follow_the_doc() {
        let p = ZoomParams::new(4, 90).unwrap();
        // 16 × 16 world on a 400 dp-wide phone: s_min = 25.
        let phone = Viewport {
            width: 400.0,
            height: 300.0,
        };
        let z = zoom_limits(phone, &b(-8, 7, -8, 7), p);
        assert_eq!((z.min, z.max), (25.0, 270.0));
        // 256 × 256 world on a 1440 px laptop: s_min ≈ 5.6.
        let laptop = Viewport {
            width: 1440.0,
            height: 900.0,
        };
        let z = zoom_limits(laptop, &b(-128, 127, -128, 127), p);
        assert_eq!(z.min, 5.625);
        // A big world hits the floor.
        let z = zoom_limits(laptop, &b(-2048, 2047, -2048, 2047), p);
        assert_eq!(z.min, 4.0);
        // A 1-wide world: s_min exceeds 90 % of the viewport, so s_max is raised to s_min.
        let z = zoom_limits(phone, &b(0, 0, 0, 0), p);
        assert_eq!((z.min, z.max), (400.0, 400.0));
        assert_eq!(z.clamp(1.0), 400.0);
        let z = zoom_limits(phone, &b(-8, 7, -8, 7), p);
        assert_eq!(
            (z.clamp(1.0), z.clamp(100.0), z.clamp(1e9)),
            (25.0, 100.0, 270.0)
        );
    }

    #[test]
    fn zoom_params_validation() {
        assert_eq!(ZoomParams::new(4, 0), Err(GridError::InvalidZoomPercent));
        assert_eq!(ZoomParams::new(4, 101), Err(GridError::InvalidZoomPercent));
        let p = ZoomParams::new(0, 100).unwrap();
        assert_eq!((p.floor_dp(), p.max_viewport_percent()), (0, 100));
    }

    #[test]
    fn recentring() {
        let w = b(-8, 7, -4, 3);
        assert!(!needs_recentre(cam(16.0, -8.0, 1.0), &w));
        assert!(needs_recentre(cam(16.5, 0.0, 1.0), &w));
        assert!(needs_recentre(cam(0.0, -8.5, 1.0), &w));
        let c = canonical_camera(cam(10_000.25, -9.5, 3.0), &w);
        assert_eq!((c.x, c.y, c.scale), (0.25, -1.5, 3.0));
        let c = canonical_camera(cam(-8.0, 4.0, 3.0), &w);
        assert_eq!((c.x, c.y), (-8.0, -4.0));
        let c = canonical_camera(cam(7.999, 3.5, 3.0), &w);
        assert_eq!((c.x, c.y), (7.999, 3.5));
        // Re-centring never changes the canonical tile under any screen point.
        let original = cam(-123.375, 77.125, 20.0);
        let moved = canonical_camera(original, &w);
        for sx in [0.0, 13.0, 200.0, 399.0] {
            for sy in [0.0, 250.0, 799.0] {
                assert_eq!(
                    hit_test(original, PHONE, &w, sx, sy).1,
                    hit_test(moved, PHONE, &w, sx, sy).1
                );
            }
        }
    }
}
