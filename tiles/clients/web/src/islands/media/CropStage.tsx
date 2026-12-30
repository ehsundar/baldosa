/**
 * The picture under a square that stays still: it moves with a finger or the arrow keys, and grows with a
 * pinch, the wheel or `+` / `-`. The crop is in source pixels (`crop.ts`). Used by the crop dialog and by
 * framing a picture for the wall.
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  centredCrop,
  panCrop,
  sourcePoint,
  viewToSource,
  zoomCropBy,
  zoomOf,
  type Crop,
} from './crop';
import type { Decoded } from './decode';

/** Arrow keys move by this share of the crop side (Shift: `KEY_PAN_FAST`). */
const KEY_PAN = 0.02;
const KEY_PAN_FAST = 0.1;
/** `+` / `-` zoom step. */
const KEY_ZOOM = 1.1;
/** Wheel zoom sensitivity (per pixel of `deltaY`). */
const WHEEL_ZOOM = 0.002;
/** The square leaves this share of the stage's shorter side on each side, to show what is cut off. */
const STAGE_MARGIN = 0.053;
/** What is cut off, and the line around what stays. */
const SHADE = 'rgb(11 19 16 / 74%)';
const EDGE = '#e3c47e';
const EDGE_PX = 3;
/** The corner of a tile, as a share of the square. */
const CORNER = 0.09;

interface Geometry {
  /** The square's edge and its top left corner, in CSS px from the stage's. */
  readonly view: number;
  readonly left: number;
  readonly top: number;
}

/** `bare`: the stage is the square, nothing around it. */
function geometryOf(el: HTMLElement | null, bare: boolean): Geometry | null {
  const w = el?.clientWidth ?? 0;
  const h = el?.clientHeight ?? 0;
  if (!(w > 0 && h > 0)) return null;
  const view = Math.min(w, h) * (bare ? 1 : 1 - 2 * STAGE_MARGIN);
  return { view, left: (w - view) / 2, top: (h - view) / 2 };
}

export function CropStage({
  image,
  crop,
  onCrop,
  minCropPx,
  label,
  className,
  stageRef,
  bare = false,
  ...rest
}: {
  image: Decoded;
  crop: Crop;
  onCrop: (next: (crop: Crop) => Crop) => void;
  minCropPx: number;
  label: string;
  className?: string;
  stageRef?: (el: HTMLCanvasElement | null) => void;
  /** Shows only what stays, up to the edges. */
  bare?: boolean;
  'aria-describedby'?: string;
}) {
  const stage = useRef<HTMLCanvasElement | null>(null);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  // The canvas as state: a dialog mounts it a render later, and it has no size while that comes in.
  const [el, setEl] = useState<HTMLCanvasElement | null>(null);
  const [size, setSize] = useState('');
  // Stable: a new function each time would take the canvas away and give it back on every render.
  const bind = useCallback(
    (c: HTMLCanvasElement | null) => {
      stage.current = c;
      setEl(c);
      stageRef?.(c);
    },
    [stageRef],
  );

  useEffect(() => {
    if (!el || typeof ResizeObserver === 'undefined') return undefined;
    const observer = new ResizeObserver(() => {
      setSize(`${el.clientWidth}x${el.clientHeight}`);
    });
    observer.observe(el);
    return () => {
      observer.disconnect();
    };
  }, [el]);

  useEffect(() => {
    const canvas = stage.current;
    const g = geometryOf(canvas, bare);
    if (!canvas || !g) return;
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth;
    const h = canvas.clientHeight;
    if (canvas.width !== Math.round(w * dpr)) canvas.width = Math.round(w * dpr);
    if (canvas.height !== Math.round(h * dpr)) canvas.height = Math.round(h * dpr);
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    const k = g.view / crop.size;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(
      image.source,
      g.left - crop.x * k,
      g.top - crop.y * k,
      image.width * k,
      image.height * k,
    );
    if (bare) return;
    const r = g.view * CORNER;
    ctx.fillStyle = SHADE;
    ctx.beginPath();
    ctx.rect(0, 0, w, h);
    ctx.roundRect(g.left, g.top, g.view, g.view, r);
    ctx.fill('evenodd');
    ctx.strokeStyle = EDGE;
    ctx.lineWidth = EDGE_PX;
    const o = EDGE_PX / 2;
    ctx.beginPath();
    ctx.roundRect(g.left - o, g.top - o, g.view + EDGE_PX, g.view + EDGE_PX, r + o);
    ctx.stroke();
  }, [crop, image, el, size, bare]);

  const pan = (dx: number, dy: number) => {
    const g = geometryOf(stage.current, bare);
    if (!g) return;
    onCrop((c) =>
      panCrop(c, -viewToSource(c, g.view, dx), -viewToSource(c, g.view, dy), image, minCropPx),
    );
  };

  /** Zooms by `factor` around a point of the stage (CSS px from its top left), else the centre. */
  const zoomBy = (factor: number, at?: { x: number; y: number }) => {
    const g = geometryOf(stage.current, bare);
    if (!g) return;
    onCrop((c) => {
      const anchor = at ? sourcePoint(c, g.view, at.x - g.left, at.y - g.top) : undefined;
      return zoomCropBy(c, zoomOf(c, image, minCropPx) * factor, image, minCropPx, anchor);
    });
  };

  const local = (e: { clientX: number; clientY: number }) => {
    const r = stage.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };

  // React's wheel listeners are passive; zooming must prevent the page from scrolling.
  useEffect(() => {
    if (!el) return undefined;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      zoomBy(Math.exp(-e.deltaY * WHEEL_ZOOM), local(e));
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      el.removeEventListener('wheel', onWheel);
    };
  });

  return (
    <canvas
      ref={bind}
      tabIndex={0}
      role="img"
      aria-roledescription="crop area"
      aria-label={label}
      className={className}
      {...rest}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        pointers.current.set(e.pointerId, local(e));
      }}
      onPointerMove={(e) => {
        const map = pointers.current;
        const prev = map.get(e.pointerId);
        if (!prev) return;
        const p = local(e);
        if (map.size === 1) {
          map.set(e.pointerId, p);
          pan(p.x - prev.x, p.y - prev.y);
          return;
        }
        // Pinch: the distance between the first two pointers sets the zoom, around their midpoint.
        const other = [...map.entries()].find(([id]) => id !== e.pointerId)?.[1];
        map.set(e.pointerId, p);
        if (!other) return;
        const before = Math.hypot(prev.x - other.x, prev.y - other.y);
        const after = Math.hypot(p.x - other.x, p.y - other.y);
        if (before > 0 && after > 0) {
          zoomBy(after / before, { x: (p.x + other.x) / 2, y: (p.y + other.y) / 2 });
        }
      }}
      onPointerUp={(e) => {
        pointers.current.delete(e.pointerId);
      }}
      onPointerCancel={(e) => {
        pointers.current.delete(e.pointerId);
      }}
      onKeyDown={(e) => {
        const g = geometryOf(stage.current, bare);
        if (!g) return;
        const step = g.view * (e.shiftKey ? KEY_PAN_FAST : KEY_PAN);
        const moves: Record<string, [number, number]> = {
          ArrowLeft: [step, 0],
          ArrowRight: [-step, 0],
          ArrowUp: [0, step],
          ArrowDown: [0, -step],
        };
        const move = moves[e.key];
        if (move) pan(move[0], move[1]);
        else if (e.key === '+' || e.key === '=') zoomBy(KEY_ZOOM);
        else if (e.key === '-' || e.key === '_') zoomBy(1 / KEY_ZOOM);
        else if (e.key === 'Home') onCrop(() => centredCrop(image));
        else return;
        e.preventDefault();
      }}
    />
  );
}
