/**
 * Camera state and motion (tiles/docs/grid-and-rendering.md §3, §4, §7.1): pan, zoom at a focal point,
 * inertia, a soft rubber-band beyond the zoom limits, short animations, and re-centring so the camera
 * never drifts far from the origin. Time is passed in explicitly so everything is testable.
 */
import {
  canonicaliseCamera,
  cameraRecentre,
  clampScale,
  zoomAt,
  zoomLimits,
  type Bounds,
  type Camera,
  type Viewport,
  type ZoomParams,
} from './math';

/** Inertia decay time constant in ms (velocity × e^(−t/τ)). */
export const INERTIA_TIME_CONSTANT_MS = 325;
/** Inertia stops below this speed, in dp per ms. */
export const INERTIA_MIN_SPEED = 0.02;
/** Gesture speeds above this (dp per ms) are capped before inertia starts. */
export const INERTIA_MAX_SPEED = 8;
/** How far beyond a zoom limit a gesture may stretch: shown = limit × (raw / limit)^k. */
export const RUBBER_BAND_EXPONENT = 0.35;
/**
 * A gesture's raw scale stops at this factor beyond a zoom limit, so holding a pinch cannot zoom on
 * indefinitely (shown: at most 2^0.35 ≈ 27 % past the limit) and reversing responds at once.
 */
export const RUBBER_BAND_MAX_STRETCH = 2;
/** Duration of the spring back to the zoom limit, and of keyboard / programmatic moves. */
export const SETTLE_MS = 220;

interface Animation {
  from: Camera;
  to: Camera;
  start: number;
  duration: number;
  /** Zoom focal point in dp; the world point under it stays fixed while the scale animates. */
  focal: { x: number; y: number } | null;
}

function easeOutCubic(t: number): number {
  const u = 1 - t;
  return 1 - u * u * u;
}

export class CameraController {
  private cam: Camera = { x: 0.5, y: 0.5, scale: 1 };
  private viewport: Viewport = { width: 1, height: 1 };
  private bounds: Bounds | null = null;
  private limits = { min: 1, max: 1 };
  private velocity = { x: 0, y: 0 };
  private lastTick: number | null = null;
  private animation: Animation | null = null;
  /** Unclamped scale while a zoom gesture is under way (rubber-band input). */
  private rawScale: number | null = null;
  private lastFocal = { x: 0, y: 0 };

  constructor(private readonly params: ZoomParams) {}

  get camera(): Camera {
    return this.cam;
  }

  get zoomRange(): { min: number; max: number } {
    return this.limits;
  }

  get viewportSize(): Viewport {
    return this.viewport;
  }

  /** True while inertia or an animation is running (the caller keeps requesting frames). */
  get moving(): boolean {
    return this.animation !== null || this.velocity.x !== 0 || this.velocity.y !== 0;
  }

  setViewport(viewport: Viewport): void {
    if (!(viewport.width > 0 && viewport.height > 0)) return;
    this.viewport = viewport;
    this.updateLimits();
    this.cam = { ...this.cam, scale: clampScale(this.cam.scale, this.limits) };
  }

  /** A new world: recompute limits and canonicalise the camera into the bounds (§3). */
  setBounds(bounds: Bounds): void {
    this.bounds = bounds;
    this.updateLimits();
    this.cam = canonicaliseCamera(bounds, {
      ...this.cam,
      scale: clampScale(this.cam.scale, this.limits),
    });
    if (this.animation) {
      this.animation = null;
    }
  }

  /** Jumps to a camera (clamped), stopping any motion. */
  jumpTo(camera: Camera): void {
    this.stop();
    this.cam = { ...camera, scale: clampScale(camera.scale, this.limits) };
    this.recentre();
  }

  /** Animates to a camera (clamped). */
  animateTo(camera: Camera, now: number, duration = SETTLE_MS): void {
    this.velocity = { x: 0, y: 0 };
    this.rawScale = null;
    this.animation = {
      from: this.cam,
      to: { ...camera, scale: clampScale(camera.scale, this.limits) },
      start: now,
      duration,
      focal: null,
    };
  }

  /** Where the camera is heading: the running animation's target, else the camera itself. */
  get target(): Camera {
    return this.animation?.to ?? this.cam;
  }

  /**
   * Animated zoom by `factor` around a focal point in dp (keyboard +/-). Composes with a running
   * animation: the zoom applies to where the camera is heading, so quick key presses add up.
   */
  animateZoom(factor: number, focalX: number, focalY: number, now: number): void {
    const running = this.animation;
    const base = running ? running.to : this.cam;
    const scale = clampScale(base.scale * factor, this.limits);
    this.velocity = { x: 0, y: 0 };
    this.rawScale = null;
    this.animation = {
      from: this.cam,
      to: zoomAt(base, this.viewport, focalX, focalY, scale),
      start: now,
      duration: SETTLE_MS,
      // A pure zoom keeps its focal point fixed; composed moves interpolate linearly.
      focal: running ? null : { x: focalX, y: focalY },
    };
  }

  /** Stops inertia and animations (a new gesture begins). */
  stop(): void {
    this.velocity = { x: 0, y: 0 };
    this.animation = null;
    this.lastTick = null;
  }

  /** Pans by a screen-space delta in dp (content follows the finger). */
  panBy(dxDp: number, dyDp: number): void {
    this.cam = {
      x: this.cam.x - dxDp / this.cam.scale,
      y: this.cam.y - dyDp / this.cam.scale,
      scale: this.cam.scale,
    };
    this.recentre();
  }

  /**
   * Multiplies the gesture scale by `factor` around a focal point. Beyond the limits the shown scale
   * follows a rubber band; `endZoomGesture` springs it back.
   */
  zoomBy(factor: number, focalX: number, focalY: number): void {
    if (!(factor > 0) || !Number.isFinite(factor)) return;
    this.animation = null;
    const { min, max } = this.limits;
    const raw = Math.min(
      max * RUBBER_BAND_MAX_STRETCH,
      Math.max(min / RUBBER_BAND_MAX_STRETCH, (this.rawScale ?? this.cam.scale) * factor),
    );
    this.rawScale = raw;
    this.lastFocal = { x: focalX, y: focalY };
    this.cam = zoomAt(this.cam, this.viewport, focalX, focalY, rubberBand(raw, this.limits));
    this.recentre();
  }

  /** Ends a zoom gesture: springs back inside the limits around the last focal point. */
  endZoomGesture(now: number): void {
    this.rawScale = null;
    const clamped = clampScale(this.cam.scale, this.limits);
    if (clamped === this.cam.scale) return;
    const { x, y } = this.lastFocal;
    this.animation = {
      from: this.cam,
      to: zoomAt(this.cam, this.viewport, x, y, clamped),
      start: now,
      duration: SETTLE_MS,
      focal: { x, y },
    };
  }

  /** Starts inertia with a release velocity in dp per ms (screen space). */
  fling(vx: number, vy: number, now: number): void {
    const speed = Math.hypot(vx, vy);
    if (!(speed >= INERTIA_MIN_SPEED)) return;
    const k = speed > INERTIA_MAX_SPEED ? INERTIA_MAX_SPEED / speed : 1;
    this.velocity = { x: vx * k, y: vy * k };
    this.lastTick = now;
  }

  /** Advances inertia and animations to `now`. Returns whether the camera changed. */
  tick(now: number): boolean {
    let changed = false;
    if (this.animation) {
      const a = this.animation;
      const t = a.duration <= 0 ? 1 : Math.min(1, (now - a.start) / a.duration);
      const e = easeOutCubic(t);
      const scale = a.from.scale + (a.to.scale - a.from.scale) * e;
      if (a.focal) {
        // Interpolate the scale and keep the focal world point fixed, like a pinch.
        const base = zoomAt(a.from, this.viewport, a.focal.x, a.focal.y, scale);
        this.cam = base;
      } else {
        this.cam = {
          x: a.from.x + (a.to.x - a.from.x) * e,
          y: a.from.y + (a.to.y - a.from.y) * e,
          scale,
        };
      }
      if (t >= 1) {
        this.cam = a.to;
        this.animation = null;
      }
      changed = true;
    }
    if (this.velocity.x !== 0 || this.velocity.y !== 0) {
      const dt = this.lastTick === null ? 0 : Math.max(0, now - this.lastTick);
      this.lastTick = now;
      if (dt > 0) {
        // Exact integral of v·e^(−t/τ) over dt.
        const decay = Math.exp(-dt / INERTIA_TIME_CONSTANT_MS);
        const dist = INERTIA_TIME_CONSTANT_MS * (1 - decay);
        this.panBy(this.velocity.x * dist, this.velocity.y * dist);
        this.velocity = { x: this.velocity.x * decay, y: this.velocity.y * decay };
        if (Math.hypot(this.velocity.x, this.velocity.y) < INERTIA_MIN_SPEED) {
          this.velocity = { x: 0, y: 0 };
          this.lastTick = null;
        }
        changed = true;
      }
    }
    if (changed) this.recentre();
    return changed;
  }

  private updateLimits(): void {
    if (!this.bounds) return;
    this.limits = zoomLimits(this.bounds, this.viewport, this.params);
  }

  /** Keeps the camera within one world size of the origin (§3), shifting any running animation too. */
  private recentre(): void {
    if (!this.bounds) return;
    const r = cameraRecentre(this.bounds, this.cam);
    if (!r.needs_recentre) return;
    const dx = r.camera.x - this.cam.x;
    const dy = r.camera.y - this.cam.y;
    this.cam = r.camera;
    if (this.animation) {
      const shift = (c: Camera): Camera => ({ x: c.x + dx, y: c.y + dy, scale: c.scale });
      this.animation = {
        ...this.animation,
        from: shift(this.animation.from),
        to: shift(this.animation.to),
      };
    }
  }
}

/** Soft limit: inside `[min, max]` unchanged; beyond, `limit × (raw / limit)^k`. */
export function rubberBand(raw: number, limits: { min: number; max: number }): number {
  if (raw > limits.max) return limits.max * Math.pow(raw / limits.max, RUBBER_BAND_EXPONENT);
  if (raw < limits.min) return limits.min * Math.pow(raw / limits.min, RUBBER_BAND_EXPONENT);
  return raw;
}
