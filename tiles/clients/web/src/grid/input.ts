/**
 * Pointer, wheel and keyboard input for the wall (tiles/docs/grid-and-rendering.md §4, §7.1): drag and
 * touch pan with inertia, pinch and wheel / trackpad zoom at the pointer, taps (a drag beyond a few dp
 * is a pan, never a tap), arrows to step from tile to tile (with Shift, or from too far away to tell
 * tiles apart: to pan), Enter to open the tile and +/- to zoom.
 */
import type { CameraController } from './camera';

/** Movement beyond this many dp turns a press into a pan. */
export const TAP_SLOP_DP = 6;
/** Presses longer than this are not taps. */
export const TAP_MAX_MS = 500;
/** Window of pointer samples used to estimate the release velocity. */
export const VELOCITY_WINDOW_MS = 100;
/** Wheel zoom: scale factor per wheel pixel (`exp(−deltaY × k)`). */
export const WHEEL_ZOOM_PER_PX = 0.002;
/** Trackpad pinch (ctrl+wheel in pixels): small deltas, so a higher rate per pixel. */
export const PINCH_ZOOM_PER_PX = 0.01;
/** Lines and pages are converted to pixels with these sizes. */
export const WHEEL_LINE_PX = 16;
/** A wheel gesture is considered over after this much quiet time (then the rubber band settles). */
export const WHEEL_IDLE_MS = 160;
/** Arrow keys pan by this fraction of the viewport's shorter side. */
export const KEY_PAN_FRACTION = 0.2;
/** +/- zoom by this factor. */
export const KEY_ZOOM_FACTOR = Math.SQRT2;

const STEPS: Readonly<Record<string, readonly [number, number]>> = {
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
  ArrowUp: [0, -1],
  ArrowDown: [0, 1],
};

export interface InputCallbacks {
  /** The camera changed (or started moving); schedule a frame. */
  readonly onChange: () => void;
  /** A tap at a point in dp relative to the canvas. */
  readonly onTap: (x: number, y: number) => void;
  /** Escape was pressed. */
  readonly onEscape?: () => void;
  /**
   * The point (dp) a tile should lift under, or `null`: a mouse or pen hovering with no button
   * pressed, or a finger resting on the wall (until it starts a pan, a pinch or lifts off).
   */
  readonly onHover?: (point: { x: number; y: number } | null) => void;
  /** An arrow key: one tile that way. `false` when tiles are too small to step to; the wall pans. */
  readonly onStep?: (dx: number, dy: number) => boolean;
  /** Enter on the tile that was stepped to. */
  readonly onEnter?: () => boolean;
  /** The wall no longer has the keyboard. */
  readonly onBlur?: () => void;
  readonly now?: () => number;
}

interface PointerInfo {
  x: number;
  y: number;
}

interface Sample {
  t: number;
  x: number;
  y: number;
}

export class WallInput {
  private readonly pointers = new Map<number, PointerInfo>();
  private samples: Sample[] = [];
  private press: { id: number; x: number; y: number; t: number; moved: boolean } | null = null;
  private pinchDistance = 0;
  private wheelTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly el: HTMLElement,
    private readonly camera: CameraController,
    private readonly cb: InputCallbacks,
  ) {
    el.addEventListener('pointerdown', this.onPointerDown);
    el.addEventListener('pointermove', this.onPointerMove);
    el.addEventListener('pointerup', this.onPointerUp);
    el.addEventListener('pointercancel', this.onPointerCancel);
    el.addEventListener('pointerleave', this.onPointerLeave);
    el.addEventListener('wheel', this.onWheel, { passive: false });
    el.addEventListener('keydown', this.onKeyDown);
    el.addEventListener('blur', this.onBlur);
  }

  dispose(): void {
    const el = this.el;
    el.removeEventListener('pointerdown', this.onPointerDown);
    el.removeEventListener('pointermove', this.onPointerMove);
    el.removeEventListener('pointerup', this.onPointerUp);
    el.removeEventListener('pointercancel', this.onPointerCancel);
    el.removeEventListener('pointerleave', this.onPointerLeave);
    el.removeEventListener('wheel', this.onWheel);
    el.removeEventListener('keydown', this.onKeyDown);
    el.removeEventListener('blur', this.onBlur);
    if (this.wheelTimer !== null) clearTimeout(this.wheelTimer);
  }

  /** A finger or a button is down. */
  get active(): boolean {
    return this.pointers.size > 0;
  }

  private now(): number {
    return (this.cb.now ?? (() => performance.now()))();
  }

  private local(e: { clientX: number; clientY: number }): PointerInfo {
    const r = this.el.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  private centroid(): PointerInfo {
    let x = 0;
    let y = 0;
    for (const p of this.pointers.values()) {
      x += p.x;
      y += p.y;
    }
    const n = Math.max(1, this.pointers.size);
    return { x: x / n, y: y / n };
  }

  private spread(): number {
    const [a, b] = [...this.pointers.values()];
    return a && b ? Math.hypot(a.x - b.x, a.y - b.y) : 0;
  }

  private readonly onPointerDown = (e: PointerEvent): void => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    this.el.focus({ preventScroll: true });
    try {
      this.el.setPointerCapture(e.pointerId);
    } catch {
      // Synthetic events in tests have no active pointer to capture.
    }
    this.camera.stop();
    const p = this.local(e);
    this.pointers.set(e.pointerId, p);
    const t = this.now();
    if (this.pointers.size === 1) {
      this.press = { id: e.pointerId, x: p.x, y: p.y, t, moved: false };
      // A resting finger lifts the tile under it; a mouse keeps its hover lift while pressed.
      this.cb.onHover?.(p);
    } else {
      this.press = null; // a second finger: this is a pinch, never a tap
      this.pinchDistance = this.spread();
      this.cb.onHover?.(null);
    }
    const c = this.centroid();
    this.samples = [{ t, x: c.x, y: c.y }];
    this.cb.onChange();
  };

  private readonly onPointerMove = (e: PointerEvent): void => {
    const prev = this.pointers.get(e.pointerId);
    if (!prev) {
      // Hovering (no button down): mouse and pen only; touch never hovers.
      if (e.pointerType !== 'touch' && this.pointers.size === 0) this.cb.onHover?.(this.local(e));
      return;
    }
    const before = this.centroid();
    const beforeSpread = this.spread();
    const p = this.local(e);
    this.pointers.set(e.pointerId, p);
    const after = this.centroid();

    if (this.press?.id === e.pointerId && !this.press.moved) {
      if (Math.hypot(p.x - this.press.x, p.y - this.press.y) <= TAP_SLOP_DP) return;
      this.press.moved = true;
      this.cb.onHover?.(null); // a pan: the wall moves, nothing stays lifted
      // Pan from the press point so the slop is not lost.
      this.camera.panBy(p.x - this.press.x, p.y - this.press.y);
    } else {
      this.camera.panBy(after.x - before.x, after.y - before.y);
    }
    if (this.pointers.size >= 2 && beforeSpread > 0) {
      const spread = this.spread();
      if (spread > 0) this.camera.zoomBy(spread / beforeSpread, after.x, after.y);
      this.pinchDistance = spread;
    }
    const t = this.now();
    this.samples.push({ t, x: after.x, y: after.y });
    while (this.samples.length > 2 && t - (this.samples[0]?.t ?? t) > VELOCITY_WINDOW_MS) {
      this.samples.shift();
    }
    this.cb.onChange();
  };

  private readonly onPointerUp = (e: PointerEvent): void => {
    if (!this.pointers.has(e.pointerId)) return;
    const t = this.now();
    const press = this.press;
    const wasPinch = this.pointers.size >= 2 || this.pinchDistance > 0;
    this.pointers.delete(e.pointerId);
    this.cb.onHover?.(e.pointerType === 'touch' ? null : this.local(e));
    if (press?.id === e.pointerId && !press.moved && t - press.t <= TAP_MAX_MS) {
      this.press = null;
      this.cb.onTap(press.x, press.y);
      return;
    }
    if (this.pointers.size === 0) {
      this.press = null;
      this.camera.endZoomGesture(t);
      if (!wasPinch) {
        const v = this.velocity(t);
        this.camera.fling(v.x, v.y, t);
      }
      this.pinchDistance = 0;
      this.cb.onChange();
    } else {
      // One finger left a pinch: continue panning from the remaining one.
      const c = this.centroid();
      this.samples = [{ t, x: c.x, y: c.y }];
    }
  };

  private readonly onPointerLeave = (e: PointerEvent): void => {
    if (e.pointerType !== 'touch' && this.pointers.size === 0) this.cb.onHover?.(null);
  };

  private readonly onPointerCancel = (e: PointerEvent): void => {
    this.pointers.delete(e.pointerId);
    this.cb.onHover?.(null);
    if (this.pointers.size === 0) {
      this.press = null;
      this.pinchDistance = 0;
      this.camera.endZoomGesture(this.now());
      this.cb.onChange();
    }
  };

  private velocity(t: number): { x: number; y: number } {
    const first = this.samples[0];
    const last = this.samples[this.samples.length - 1];
    if (!first || !last || last === first) return { x: 0, y: 0 };
    // Released after holding still: no fling.
    if (t - last.t > VELOCITY_WINDOW_MS / 2) return { x: 0, y: 0 };
    const dt = last.t - first.t;
    if (dt <= 0) return { x: 0, y: 0 };
    return { x: (last.x - first.x) / dt, y: (last.y - first.y) / dt };
  }

  private readonly onWheel = (e: WheelEvent): void => {
    e.preventDefault();
    this.camera.stop();
    const unit =
      e.deltaMode === WheelEvent.DOM_DELTA_LINE
        ? WHEEL_LINE_PX
        : e.deltaMode === WheelEvent.DOM_DELTA_PAGE
          ? this.el.clientHeight
          : 1;
    const dx = e.deltaX * unit;
    const dy = e.deltaY * unit;
    const p = this.local(e);
    // Trackpad pinch arrives as ctrl+wheel; a mouse wheel scrolls in lines or in large integer
    // steps on one axis; Cmd (macOS) or Ctrl with any scroll zooms too. All of these zoom. Any
    // other wheel (two-finger trackpad scroll) pans.
    const mouseWheel =
      e.deltaMode !== WheelEvent.DOM_DELTA_PIXEL ||
      (e.deltaX === 0 && Number.isInteger(e.deltaY) && Math.abs(e.deltaY) >= 50);
    if (e.ctrlKey || e.metaKey || mouseWheel) {
      const rate = e.ctrlKey && !mouseWheel ? PINCH_ZOOM_PER_PX : WHEEL_ZOOM_PER_PX;
      this.camera.zoomBy(Math.exp(-dy * rate), p.x, p.y);
      if (this.wheelTimer !== null) clearTimeout(this.wheelTimer);
      this.wheelTimer = setTimeout(() => {
        this.wheelTimer = null;
        this.camera.endZoomGesture(this.now());
        this.cb.onChange();
      }, WHEEL_IDLE_MS);
    } else {
      this.camera.panBy(-dx, -dy);
    }
    this.cb.onChange();
  };

  private readonly onBlur = (): void => {
    this.cb.onBlur?.();
  };

  private readonly onKeyDown = (e: KeyboardEvent): void => {
    if (e.altKey || e.metaKey || e.ctrlKey) return;
    const towards = STEPS[e.key];
    if (towards && !e.shiftKey && this.cb.onStep?.(towards[0], towards[1])) {
      e.preventDefault();
      return;
    }
    if (e.key === 'Enter' && !e.repeat && this.cb.onEnter?.()) {
      e.preventDefault();
      return;
    }
    const vp = this.camera.viewportSize;
    const step = Math.min(vp.width, vp.height) * KEY_PAN_FRACTION;
    const now = this.now();
    // Compose with a running animation so repeated presses add up.
    const cam = this.camera.target;
    const pan = (dx: number, dy: number): void => {
      this.camera.animateTo(
        { x: cam.x + dx / cam.scale, y: cam.y + dy / cam.scale, scale: cam.scale },
        now,
      );
    };
    switch (e.key) {
      case 'ArrowLeft':
        pan(-step, 0);
        break;
      case 'ArrowRight':
        pan(step, 0);
        break;
      case 'ArrowUp':
        pan(0, -step);
        break;
      case 'ArrowDown':
        pan(0, step);
        break;
      case '+':
      case '=':
        this.camera.animateZoom(KEY_ZOOM_FACTOR, vp.width / 2, vp.height / 2, now);
        break;
      case '-':
      case '_':
        this.camera.animateZoom(1 / KEY_ZOOM_FACTOR, vp.width / 2, vp.height / 2, now);
        break;
      case 'Escape':
        this.cb.onEscape?.();
        return;
      default:
        return;
    }
    e.preventDefault();
    this.cb.onChange();
  };
}
