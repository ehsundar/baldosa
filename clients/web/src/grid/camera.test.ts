import { describe, expect, it } from 'vitest';
import { CameraController, RUBBER_BAND_MAX_STRETCH, SETTLE_MS, rubberBand } from './camera';

const PARAMS = { zoom_out_floor_dp: 4, zoom_in_max_viewport_percent: 90 };
const BOUNDS = { min_x: -8, max_x: 7, min_y: -8, max_y: 7 }; // 16 × 16

function controller() {
  const c = new CameraController(PARAMS);
  c.setViewport({ width: 400, height: 800 });
  c.setBounds(BOUNDS);
  return c;
}

describe('CameraController', () => {
  it('derives zoom limits from the world and viewport (§4)', () => {
    const c = controller();
    expect(c.zoomRange).toEqual({ min: 50, max: 360 });
    c.jumpTo({ x: 0, y: 0, scale: 1 });
    expect(c.camera.scale).toBe(50);
  });

  it('pans with the finger and re-centres past one world size', () => {
    const c = controller();
    c.jumpTo({ x: 0.5, y: 0.5, scale: 100 });
    c.panBy(-100, 0); // content moves left → camera moves right by one tile
    expect(c.camera.x).toBe(1.5);
    c.panBy(-100 * 16, 0); // +16 tiles → 17.5 > W → re-centred by one world width
    expect(c.camera.x).toBe(1.5);
  });

  it('zooms around the focal point and rubber-bands beyond the limit, then settles', () => {
    const c = controller();
    c.jumpTo({ x: 0, y: 0, scale: 300 });
    c.zoomBy(2, 200, 400); // focal point at the centre: position unchanged
    expect(c.camera.x).toBe(0);
    expect(c.camera.scale).toBeGreaterThan(360);
    expect(c.camera.scale).toBeLessThan(600);
    expect(c.camera.scale).toBeCloseTo(rubberBand(600, c.zoomRange));
    c.endZoomGesture(0);
    expect(c.moving).toBe(true);
    c.tick(SETTLE_MS);
    expect(c.camera.scale).toBe(360);
    expect(c.moving).toBe(false);
  });

  it('stops the rubber band at a bounded stretch, however long the gesture goes on', () => {
    const c = controller();
    const { min } = c.zoomRange;
    c.jumpTo({ x: 0, y: 0, scale: min });
    for (let i = 0; i < 200; i++) c.zoomBy(0.8, 200, 400);
    const floor = rubberBand(min / RUBBER_BAND_MAX_STRETCH, c.zoomRange);
    expect(c.camera.scale).toBeCloseTo(floor);
    // Reversing responds at once: no dead zone from accumulated overshoot.
    c.zoomBy(1.25, 200, 400);
    expect(c.camera.scale).toBeGreaterThan(floor);
  });

  it('keeps the world point under an off-centre focal point fixed', () => {
    const c = controller();
    c.jumpTo({ x: 0, y: 0, scale: 100 });
    const before = 0 + (300 - 200) / 100; // world x under screen x = 300
    c.zoomBy(1.5, 300, 400);
    const after = c.camera.x + (300 - 200) / c.camera.scale;
    expect(after).toBeCloseTo(before, 12);
  });

  it('coasts with inertia and comes to rest', () => {
    const c = controller();
    c.jumpTo({ x: 0, y: 0, scale: 100 });
    c.fling(1, 0, 0); // 1 dp/ms to the right: content moves right, camera left
    let t = 0;
    while (c.moving && t < 10_000) {
      t += 16;
      c.tick(t);
    }
    expect(c.moving).toBe(false);
    // Total distance ≈ v·τ = 325 dp = 3.25 tiles.
    expect(c.camera.x).toBeLessThan(-3);
    expect(c.camera.x).toBeGreaterThan(-3.3);
  });

  it('composes keyboard moves with a running animation', () => {
    const c = controller();
    c.jumpTo({ x: 0, y: 0, scale: 100 });
    c.animateTo({ x: 1, y: 0, scale: 100 }, 0);
    c.animateZoom(2, 200, 400, 10); // focal point at the centre
    c.tick(10 + SETTLE_MS);
    expect(c.camera).toEqual({ x: 1, y: 0, scale: 200 });
  });

  it('canonicalises the camera on a new world (§3)', () => {
    const c = controller();
    c.jumpTo({ x: 7.5, y: 0.5, scale: 100 });
    c.setBounds({ min_x: -8, max_x: 3, min_y: -8, max_y: 7 }); // W = 12
    expect(c.camera.x).toBe(-4.5);
  });
});
