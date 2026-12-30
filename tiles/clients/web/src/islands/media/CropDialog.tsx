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
import { centredCrop, clampCrop, finalCrop, maxZoom, zoomCropBy, zoomOf, type Crop } from './crop';
import { CropStage } from './CropStage';
import type { Decoded } from './decode';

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
  const { image, minCropPx } = request;

  // The tile preview.
  useEffect(() => {
    const t = tile.current;
    const tc = t?.getContext('2d');
    if (!t || !tc) return;
    const tp = Math.round(TILE_PREVIEW_PX * (window.devicePixelRatio || 1));
    if (t.width !== tp) t.width = tp;
    if (t.height !== tp) t.height = tp;
    tc.imageSmoothingQuality = 'high';
    tc.clearRect(0, 0, tp, tp);
    tc.drawImage(image.source, crop.x, crop.y, crop.size, crop.size, 0, 0, tp, tp);
  }, [crop, image]);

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
        <CropStage
          image={image}
          crop={crop}
          onCrop={setCrop}
          minCropPx={minCropPx}
          label={`Crop area. ${describe}`}
          aria-describedby={helpId}
          className="size-full touch-none focus-ring-inset"
          stageRef={(el) => {
            stage.current = el;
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
