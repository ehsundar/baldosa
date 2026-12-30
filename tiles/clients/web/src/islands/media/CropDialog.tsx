/**
 * The square-crop dialog of the `image_upload` island (media/docs/media-pipeline.md §2.1): a fixed square
 * viewport over the picture; the user pans (drag, arrow keys) and zooms (wheel, pinch, the zoom
 * slider, `+` / `-`) the picture under it. The result is a crop in source pixels (`crop.ts`). For the
 * tile picture (position 0) it also shows how the square will look as a tile.
 *
 * `const { edit, dialog } = useCropDialog()`: render `dialog`; `await edit(request)` gives the crop, or
 * `null` when cancelled.
 */
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Button } from '@ehsandar/bui/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@ehsandar/bui/components/ui/dialog';
import {
  centredCrop,
  clampCrop,
  finalCrop,
  maxZoom,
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
/** The viewport square leaves this share of the stage on each side to show what is cut off. */
const STAGE_MARGIN = 0.08;
/** Tile preview edge in CSS px (a mid-zoom tile on the wall). */
const TILE_PREVIEW_PX = 64;

export interface CropRequest {
  readonly image: Decoded;
  readonly crop: Crop | null;
  readonly minCropPx: number;
  /** Position 0: show the tile preview. */
  readonly asTile: boolean;
  readonly title: string;
}

interface Open {
  readonly request: CropRequest;
  readonly resolve: (crop: Crop | null) => void;
}

export function useCropDialog(): {
  edit: (r: CropRequest) => Promise<Crop | null>;
  dialog: ReactNode;
} {
  const [open, setOpen] = useState<Open | null>(null);
  const edit = useCallback(
    (request: CropRequest) =>
      new Promise<Crop | null>((resolve) => {
        setOpen((previous) => {
          previous?.resolve(null);
          return { request, resolve };
        });
      }),
    [],
  );
  const finish = (crop: Crop | null) => {
    if (!open) return;
    const { request, resolve } = open;
    setOpen(null);
    resolve(crop ? finalCrop(crop, request.image, request.minCropPx) : null);
  };
  const dialog = (
    <Dialog
      open={open !== null}
      onOpenChange={(o) => {
        if (!o) finish(null);
      }}
    >
      {open && (
        <CropContent
          key={open.request.title + String(open.request.image.width)}
          request={open.request}
          onDone={finish}
        />
      )}
    </Dialog>
  );
  return { edit, dialog };
}

function CropContent({
  request,
  onDone,
}: {
  request: CropRequest;
  onDone: (crop: Crop | null) => void;
}) {
  const helpId = useId();
  const [crop, setCrop] = useState<Crop>(() =>
    clampCrop(request.crop ?? centredCrop(request.image), request.image, request.minCropPx),
  );
  const stage = useRef<HTMLCanvasElement | null>(null);
  const tile = useRef<HTMLCanvasElement | null>(null);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const { image, minCropPx } = request;
  // The stage canvas as state: Radix mounts the portal a render after this component, so the canvas
  // appears later than the first effects; its width is 0 while the dialog animates in.
  const [stageEl, setStageEl] = useState<HTMLCanvasElement | null>(null);
  const [stageWidth, setStageWidth] = useState(0);
  const bindStage = (el: HTMLCanvasElement | null) => {
    stage.current = el;
    setStageEl(el);
  };

  useEffect(() => {
    const canvas = stageEl;
    if (!canvas || typeof ResizeObserver === 'undefined') return undefined;
    const observer = new ResizeObserver(() => {
      setStageWidth(canvas.clientWidth);
    });
    observer.observe(canvas);
    return () => {
      observer.disconnect();
    };
  }, [stageEl]);

  const geometry = (): { edge: number; view: number; margin: number } | null => {
    const edge = stage.current?.clientWidth ?? 0;
    if (!(edge > 0)) return null;
    const margin = edge * STAGE_MARGIN;
    return { edge, view: edge - 2 * margin, margin };
  };

  // Draw the picture under the square, dimming what is cut off, and the tile preview.
  useEffect(() => {
    const canvas = stage.current;
    const edge = canvas?.clientWidth ?? 0;
    if (!canvas || !(edge > 0)) return;
    const margin = edge * STAGE_MARGIN;
    const view = edge - 2 * margin;
    const dpr = window.devicePixelRatio || 1;
    const px = Math.round(edge * dpr);
    if (canvas.width !== px) canvas.width = px;
    if (canvas.height !== px) canvas.height = px;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, edge, edge);
    const k = view / crop.size;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(
      image.source,
      margin - crop.x * k,
      margin - crop.y * k,
      image.width * k,
      image.height * k,
    );
    ctx.fillStyle = 'rgb(0 0 0 / 55%)';
    ctx.beginPath();
    ctx.rect(0, 0, edge, edge);
    ctx.rect(margin, margin, view, view);
    ctx.fill('evenodd');
    ctx.strokeStyle = '#ffffff';
    ctx.lineWidth = 1;
    ctx.strokeRect(margin + 0.5, margin + 0.5, view - 1, view - 1);
    const t = tile.current;
    const tc = t?.getContext('2d');
    if (t && tc) {
      const tp = Math.round(TILE_PREVIEW_PX * dpr);
      if (t.width !== tp) t.width = tp;
      if (t.height !== tp) t.height = tp;
      tc.imageSmoothingQuality = 'high';
      tc.clearRect(0, 0, tp, tp);
      tc.drawImage(image.source, crop.x, crop.y, crop.size, crop.size, 0, 0, tp, tp);
    }
  }, [crop, image, stageEl, stageWidth]);

  const pan = (dxView: number, dyView: number) => {
    const g = geometry();
    if (!g) return;
    setCrop((c) =>
      panCrop(
        c,
        -viewToSource(c, g.view, dxView),
        -viewToSource(c, g.view, dyView),
        image,
        minCropPx,
      ),
    );
  };

  /** Zooms by `factor` around a stage point (CSS px from the canvas's top left), else the centre. */
  const zoomBy = (factor: number, at?: { x: number; y: number }) => {
    const g = geometry();
    if (!g) return;
    setCrop((c) => {
      const anchor = at ? sourcePoint(c, g.view, at.x - g.margin, at.y - g.margin) : undefined;
      return zoomCropBy(c, zoomOf(c, image, minCropPx) * factor, image, minCropPx, anchor);
    });
  };

  const local = (e: { clientX: number; clientY: number }) => {
    const r = stage.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };

  // React's wheel listeners are passive; zooming must prevent the page from scrolling.
  useEffect(() => {
    const canvas = stage.current;
    if (!canvas) return undefined;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = canvas.getBoundingClientRect();
      const g = geometry();
      if (!g) return;
      const at = { x: e.clientX - r.left, y: e.clientY - r.top };
      setCrop((c) => {
        const anchor = sourcePoint(c, g.view, at.x - g.margin, at.y - g.margin);
        return zoomCropBy(
          c,
          zoomOf(c, image, minCropPx) * Math.exp(-e.deltaY * WHEEL_ZOOM),
          image,
          minCropPx,
          anchor,
        );
      });
    };
    canvas.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      canvas.removeEventListener('wheel', onWheel);
    };
  });

  const final = finalCrop(crop, image, minCropPx);
  const describe = `Square of ${final.size} pixels, ${final.x} from the left and ${final.y} from the top of a ${image.width} by ${image.height} picture.`;
  const zoom = zoomOf(crop, image, minCropPx);
  const top = maxZoom(image, minCropPx);

  return (
    <DialogContent
      className="sm:max-w-lg"
      onKeyDown={(e) => {
        // Escape closes only this dialog, not the screen underneath.
        if (e.key === 'Escape') e.stopPropagation();
      }}
      onOpenAutoFocus={(e) => {
        e.preventDefault();
        stage.current?.focus();
      }}
    >
      <DialogHeader>
        <DialogTitle>{request.title}</DialogTitle>
        <DialogDescription id={helpId}>
          Drag to move, pinch or scroll to zoom.
          <span className="sr-only">
            {' '}
            With the keyboard: arrow keys move, + and − zoom, Home resets.
          </span>
        </DialogDescription>
      </DialogHeader>
      <div className="aspect-square w-full overflow-hidden rounded-tile bg-black">
        <canvas
          ref={bindStage}
          tabIndex={0}
          role="img"
          aria-roledescription="crop area"
          aria-label={`Crop area. ${describe}`}
          aria-describedby={helpId}
          className="size-full touch-none focus-ring-inset"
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
            const g = geometry();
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
            else if (e.key === 'Home') setCrop(centredCrop(image));
            else return;
            e.preventDefault();
          }}
        />
      </div>
      <div className="flex items-center gap-4">
        <label className="flex flex-1 items-center gap-3 text-sm">
          <span>Zoom</span>
          <input
            type="range"
            min={1}
            max={top}
            step="any"
            value={zoom}
            disabled={top <= 1}
            aria-valuetext={`${zoom.toFixed(1)}×`}
            className="flex-1"
            onChange={(e) => {
              const z = Number(e.target.value);
              if (Number.isFinite(z)) setCrop((c) => zoomCropBy(c, z, image, minCropPx));
            }}
          />
        </label>
        {request.asTile && (
          <figure className="flex flex-col items-center gap-1">
            <canvas
              ref={tile}
              aria-hidden="true"
              className="size-16 rounded-tile border border-black/20"
            />
            <figcaption className="text-xs text-muted-foreground">As a tile</figcaption>
          </figure>
        )}
      </div>
      <p className="sr-only" aria-live="polite">
        {describe}
      </p>
      <DialogFooter>
        <Button
          variant="secondary"
          onClick={() => {
            onDone(null);
          }}
        >
          Cancel
        </Button>
        <Button
          onClick={() => {
            onDone(crop);
          }}
        >
          Use this crop
        </Button>
      </DialogFooter>
    </DialogContent>
  );
}
