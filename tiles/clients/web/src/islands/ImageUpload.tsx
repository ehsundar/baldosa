/**
 * `image_upload` island (bui/docs/server-driven-ui.md §4.2, media/docs/media-pipeline.md §2–3): the ordered
 * picture list of a listing. Position 0 is the tile.
 *
 * - Add: file picker, drag and drop onto the island, or paste. Each file is checked against the caps
 *   (props from `[limits.images]`, plus side / megapixel caps from `/v1/config`), decoded with its EXIF
 *   orientation, downscaled if it is over the pixel cap, then square-cropped.
 * - Upload: slot → direct `PUT` with progress (cancel, retry) → complete with the crop → processing is
 *   polled until ready (`media/job.ts`). The original bytes are sent with the crop rectangle; the
 *   server crops (docs/08 §2: "submit a square crop").
 * - Reorder (drag, or the move buttons), remove (with an undo), re-crop (pictures picked in this
 *   session; earlier pictures can be replaced), first = the tile.
 * - The tile takes the same room empty, uploading and ready: its buttons and status lie on the picture
 *   and the line under it is always there, so that the fields below do not move under a finger.
 *
 * A form input: it writes the ordered image ids under `name` (§5), validates `min` / `max` and uploads
 * in flight, and shows server field errors. It announces its tile picture to `tile_preview` and its
 * accents to `colour_picker` (`form-link.ts`).
 */
import { useEffect, useId, useLayoutEffect, useReducer, useRef, useState } from 'react';
import { ArrowDown, ArrowUp } from 'lucide-react';
import { BuiIcon } from '@ehsandar/bui';
import { useField, type IslandProps } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { FieldError } from '@ehsandar/bui/components/ui/field';
import { Loading } from '@ehsandar/bui/components/ui/loading';
import { Progress } from '@ehsandar/bui/components/ui/progress';
import { cn } from '@ehsandar/bui/lib/utils';
import { bindIslandField, emitIslandField, type IslandField } from './form-link';
import { imageUrl, type ImageInfo, type MediaApi } from './media/api';
import { useCropDialog } from './media/CropDialog';
import { centredCrop, type Crop } from './media/crop';
import { cropThumbnail, decodeImage, downscale, headBytes, type Decoded } from './media/decode';
import { ImageJob, type JobDeps, type JobSource, type JobState } from './media/job';
import type { PutFn } from './media/put';
import {
  SNIFF_BYTES,
  checkDimensions,
  checkFile,
  contentTypeOf,
  formatBytes,
  formatTypes,
  sniffImageType,
  type ImageRules,
} from './media/validate';

export interface ImageUploadProps {
  readonly name: string;
  readonly label: string;
  readonly value?: readonly string[];
  readonly min?: number | null;
  readonly max: number;
  readonly min_crop_px: number;
  readonly max_bytes: number;
  readonly accepted_types?: readonly string[];
}

export interface ImageUploadServices {
  readonly media: MediaApi;
  readonly put: PutFn;
  /** `/v1/config` `cdn_base_url` (variant URLs when the server lists none). */
  readonly cdnBaseUrl: string;
  /** `/v1/config` `limits.images.variant_sizes_px`. */
  readonly variantSizes: readonly number[];
  /** `/v1/config` `limits.images.max_original_side_px` / `max_original_megapixels`. */
  readonly maxSidePx: number | null;
  readonly maxMegapixels: number | null;
  /** Test hooks. */
  readonly decode?: (blob: Blob) => Promise<Decoded>;
  readonly thumbnail?: (img: Decoded, crop: Crop, px: number) => Promise<string>;
  readonly jobDeps?: Partial<Pick<JobDeps, 'now' | 'sleep' | 'pollIntervalMs' | 'pollTimeoutMs'>>;
  /** Test hook: answers the crop dialog (default: the dialog). */
  readonly crop?: (request: { image: Decoded; crop: Crop | null }) => Promise<Crop | null>;
}

/** Thumbnail edge in the list, CSS px. */
const THUMB_CSS_PX = 72;
/** The tile picture, in CSS px. */
const HERO_CSS_PX = 256;
/** Edge of the local crop preview (also feeds the live tile preview until processed), px. */
const LOCAL_PREVIEW_PX = 256;
/** Edge a live `tile_preview` draws at, CSS px (`size-48`). */
const TILE_PREVIEW_CSS_PX = 192;

/** The picture as picked in this session: enough to crop it again or upload it again. */
interface LocalSource {
  readonly blob: Blob;
  readonly contentType: string;
  readonly width: number;
  readonly height: number;
  crop: Crop;
}

interface Item {
  readonly key: number;
  /** The id the form submits (for a re-crop: the old one until the new one is known). */
  imageId: string | null;
  job: ImageJob | null;
  state: JobState | null;
  info: ImageInfo | null;
  /** Object URL of the local crop preview (revoked on removal). */
  localThumb: string | null;
  local: LocalSource | null;
  /** From `value`: not uploaded in this session. */
  readonly existing: boolean;
}

/** A removed picture and where it was. */
interface Removed {
  readonly item: Item;
  readonly index: number;
}

let nextKey = 0;

/** Ends an item: stops its job and frees its preview. */
function dispose(item: Item): void {
  item.job?.cancel();
  item.job = null;
  if (item.localThumb) URL.revokeObjectURL(item.localThumb);
  item.localThumb = null;
}

/** The removed picture is gone for good. */
function forget(removed: { current: Removed | null }): void {
  if (removed.current) dispose(removed.current.item);
  removed.current = null;
}

const IN_FLIGHT = new Set(['requesting', 'uploading', 'completing']);

function idsOf(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === 'string') : [];
}

/** Ids the form submits: every picture with an id that has not failed. */
export function submittedIds(items: readonly Item[]): string[] {
  return items.flatMap((i) =>
    i.imageId !== null && i.state?.phase !== 'failed' ? [i.imageId] : [],
  );
}

/** The message for the current pictures, or `null`. */
export function checkItems(items: readonly Item[], min: number, max: number): string | null {
  if (items.some((i) => IN_FLIGHT.has(i.state?.phase ?? ''))) {
    return 'Wait for the pictures to finish uploading.';
  }
  if (items.some((i) => i.state?.phase === 'failed')) {
    return 'Remove or retry the pictures that could not be uploaded.';
  }
  const count = submittedIds(items).length;
  if (count < min) return min === 1 ? 'Add a picture.' : `Add at least ${min} pictures.`;
  if (count > max) return `Up to ${max} pictures.`;
  return null;
}

function statusText(item: Item): string {
  const s = item.state;
  if (!s) return '';
  switch (s.phase) {
    case 'requesting':
      return 'Preparing upload…';
    case 'uploading':
      return `Uploading ${s.total > 0 ? Math.floor((s.loaded / s.total) * 100) : 0}%`;
    case 'completing':
      return 'Sending crop…';
    case 'processing':
      if (item.existing && !item.info && item.job?.source.kind === 'existing') {
        return s.slow ? 'Still processing. Check again in a moment.' : 'Loading…';
      }
      return s.slow ? 'Taking longer than usual.' : 'Processing…';
    case 'ready':
      return '';
    case 'failed':
      return s.error ?? 'Could not upload.';
    case 'cancelled':
      return 'Upload cancelled.';
  }
}

export function makeImageUpload(services: ImageUploadServices) {
  return function ImageUpload({ props }: IslandProps<ImageUploadProps>) {
    const id = useId();
    const max = Number.isInteger(props.max) ? props.max : 0;
    const min = Number.isInteger(props.min) ? (props.min ?? 0) : 0;
    const types = Array.isArray(props.accepted_types) ? props.accepted_types : [];
    const rules: ImageRules = {
      acceptedTypes: types,
      maxBytes: props.max_bytes,
      minCropPx: props.min_crop_px,
      maxSidePx: services.maxSidePx,
      maxMegapixels: services.maxMegapixels,
    };

    const items = useRef<Item[]>([]);
    const [, render] = useReducer((n: number) => n + 1, 0);
    const field = useField<string[]>(props.name, idsOf(props.value), () =>
      checkItems(items.current, min, max),
    );
    const { setValue, error, setError, bindInput } = field;
    const [notice, setNotice] = useState<string | null>(null);
    const [announcement, setAnnouncement] = useState('');
    const [dragOver, setDragOver] = useState(false);
    const [preparing, setPreparing] = useState(false);
    const dragKey = useRef<number | null>(null);
    const replaceKey = useRef<number | null>(null);
    const fileInput = useRef<HTMLInputElement | null>(null);
    const root = useRef<HTMLDivElement | null>(null);
    /** The picture removed last, until something else is added or removed. */
    const removed = useRef<Removed | null>(null);
    const applied = useRef<string | null>(null);
    const cropDialog = useCropDialog();
    const editCrop = (request: Parameters<typeof cropDialog.edit>[0]) =>
      services.crop ? services.crop(request) : cropDialog.edit(request);

    const urlOf = (item: Item, cssPx: number): string | null => {
      const px = cssPx * (globalThis.devicePixelRatio || 1);
      if (item.info?.status === 'ready' && item.imageId !== null) {
        return imageUrl(
          { id: item.imageId, urls: item.info.urls },
          px,
          services.cdnBaseUrl,
          services.variantSizes,
        );
      }
      return item.localThumb;
    };

    const islandField = (): IslandField => {
      const accents: string[] = [];
      for (const item of items.current) {
        const a = item.info?.accent;
        if (a && !accents.includes(a)) accents.push(a);
      }
      const first = items.current[0];
      return {
        kind: 'image_upload',
        name: props.name,
        tile: first
          ? { url: urlOf(first, TILE_PREVIEW_CSS_PX), accent: first.info?.accent ?? null }
          : null,
        accents,
      };
    };
    const islandFieldRef = useRef(islandField);
    useLayoutEffect(() => {
      islandFieldRef.current = islandField;
    });

    /** The items changed: re-render, submit their ids, re-check a shown error, tell linked islands. */
    const changed = () => {
      setValue(submittedIds(items.current));
      if (error !== null) setError(checkItems(items.current, min, max));
      render();
      if (root.current) emitIslandField(root.current, islandField());
    };
    const changedRef = useRef(changed);
    useLayoutEffect(() => {
      changedRef.current = changed;
    });

    /** Starts a job for `item` (replacing any earlier one); its progress updates the item. */
    const launch = (item: Item, source: JobSource, crop: Crop) => {
      item.job?.cancel();
      const job: ImageJob = new ImageJob(
        source,
        crop,
        { api: services.media, put: services.put, ...services.jobDeps },
        (state) => {
          if (item.job !== job) return;
          item.state = state;
          if (state.imageId !== null && state.phase !== 'failed') item.imageId = state.imageId;
          if (state.info) item.info = state.info;
          changedRef.current();
        },
      );
      item.job = job;
      item.state = job.state;
      queueMicrotask(() => void job.run());
    };

    // The pictures the document brings; a refetched screen with the same ones keeps what is on screen.
    const valueKey = JSON.stringify(idsOf(props.value));
    useEffect(() => {
      if (applied.current === valueKey) return;
      applied.current = valueKey;
      forget(removed);
      items.current.forEach(dispose);
      items.current = idsOf(JSON.parse(valueKey)).map((imageId) => {
        const item: Item = {
          key: ++nextKey,
          imageId,
          job: null,
          state: null,
          info: null,
          localThumb: null,
          local: null,
          existing: true,
        };
        launch(item, { kind: 'existing', imageId }, { x: 0, y: 0, size: 0 });
        return item;
      });
      changedRef.current();
    }, [valueKey]);

    // Linked islands can ask for the current field; jobs stop when the island goes.
    useEffect(() => {
      const el = root.current;
      const unbind = el ? bindIslandField(el, () => islandFieldRef.current()) : undefined;
      return () => {
        unbind?.();
        items.current.forEach(dispose);
        forget(removed);
      };
    }, []);

    const indexOf = (key: number) => items.current.findIndex((i) => i.key === key);

    const move = (key: number, to: number) => {
      const list = items.current;
      const from = indexOf(key);
      if (from < 0 || to < 0 || to >= list.length || from === to) return;
      const next = [...list];
      const [item] = next.splice(from, 1);
      if (!item) return;
      next.splice(to, 0, item);
      items.current = next;
      setAnnouncement(
        to === 0
          ? 'Picture moved to position 1. It is now the tile.'
          : `Picture moved to position ${to + 1} of ${next.length}.`,
      );
      changed();
    };

    /** The id to focus once it is there: the button that adds a picture is another one with and without
     * pictures, and Undo goes when it is pressed. */
    const refocus = useRef<string | null>(null);
    useLayoutEffect(() => {
      if (refocus.current === null) return;
      const target = document.getElementById(refocus.current);
      refocus.current = null;
      target?.focus();
    });

    const remove = (key: number) => {
      const i = indexOf(key);
      const item = items.current[i];
      if (!item) return;
      forget(removed);
      // An upload that is cancelled or failed has nothing to bring back.
      const phase = item.state?.phase ?? 'ready';
      if (phase === 'ready' || phase === 'processing') removed.current = { item, index: i };
      else dispose(item);
      items.current = items.current.filter((x) => x.key !== key);
      setAnnouncement(
        i === 0 && items.current.length > 0
          ? 'Picture removed. The next picture is now the tile.'
          : 'Picture removed.',
      );
      refocus.current = id;
      changed();
    };

    const undoRemove = () => {
      const last = removed.current;
      if (!last || preparing || items.current.length >= max) return;
      removed.current = null;
      items.current = items.current.toSpliced(last.index, 0, last.item);
      setAnnouncement('Picture restored.');
      refocus.current = `${id}-remove-${last.item.key}`;
      changed();
    };

    const thumbOf = async (decoded: Decoded, crop: Crop): Promise<string | null> => {
      try {
        return await (services.thumbnail ?? cropThumbnail)(decoded, crop, LOCAL_PREVIEW_PX);
      } catch {
        return null;
      }
    };

    const addOne = async (
      file: File,
      position: number,
      replace: number | null,
    ): Promise<boolean> => {
      const sniffed = sniffImageType(await headBytes(file, SNIFF_BYTES));
      const contentType = contentTypeOf(file, sniffed);
      const fileError = checkFile(file, contentType, rules);
      if (fileError) {
        setNotice(`${file.name}: ${fileError}`);
        return false;
      }
      let decoded: Decoded;
      try {
        decoded = await (services.decode ?? decodeImage)(file);
      } catch {
        setNotice(
          `${file.name}: This file isn't a supported picture. Use ${formatTypes(rules.acceptedTypes)}.`,
        );
        return false;
      }
      let blob: Blob = file;
      let uploadType = contentType;
      try {
        const dims = checkDimensions(decoded.width, decoded.height, rules);
        if (!dims.ok) {
          setNotice(`${file.name}: ${dims.message}`);
          return false;
        }
        if (dims.scale < 1) {
          const small = await downscale(decoded, dims.width, dims.height, contentType);
          decoded.close();
          decoded = small.decoded;
          blob = small.blob;
          uploadType = small.blob.type || contentType;
          if (blob.size > rules.maxBytes) {
            setNotice(
              `${file.name}: This picture is too large. Up to ${formatBytes(rules.maxBytes)} per picture.`,
            );
            return false;
          }
        }
        const crop = await editCrop({
          image: decoded,
          crop: centredCrop(decoded),
          minCropPx: rules.minCropPx,
          asTile: position === 0,
          title: position === 0 ? 'Crop the tile picture' : 'Crop the picture',
        });
        if (!crop) return false;
        const item: Item = {
          key: ++nextKey,
          imageId: null,
          job: null,
          state: null,
          info: null,
          localThumb: await thumbOf(decoded, crop),
          local: {
            blob,
            contentType: uploadType,
            width: decoded.width,
            height: decoded.height,
            crop,
          },
          existing: false,
        };
        const next = [...items.current];
        if (replace !== null) {
          const old = next[position];
          if (old) dispose(old);
          next.splice(position, 1, item);
        } else {
          next.splice(position, 0, item);
        }
        items.current = next;
        forget(removed);
        setAnnouncement(`Uploading picture ${position + 1}.`);
        launch(item, { kind: 'upload', blob, contentType: uploadType }, crop);
        changed();
        return true;
      } finally {
        decoded.close();
      }
    };

    /** Adds (or, with `replace`, replaces one picture with) the given files, one crop at a time. */
    const addFiles = async (files: readonly File[], replace: number | null = null) => {
      if (preparing || files.length === 0) return;
      setNotice(null);
      const room = replace !== null ? 1 : max - items.current.length;
      if (room <= 0) {
        setNotice(`Up to ${max} pictures. Remove one to add another.`);
        return;
      }
      const picked = files.slice(0, room);
      if (files.length > room) {
        setNotice(
          `Only ${room} more ${room === 1 ? 'picture fits' : 'pictures fit'} (up to ${max}).`,
        );
      }
      setPreparing(true);
      try {
        for (const file of picked) {
          const target = replace !== null ? indexOf(replace) : items.current.length;
          const ok = await addOne(file, target, replace);
          if (!ok && replace !== null) break;
        }
      } finally {
        setPreparing(false);
      }
    };
    const addFilesRef = useRef(addFiles);
    useLayoutEffect(() => {
      addFilesRef.current = addFiles;
    });

    /** Re-crop a picture picked in this session: a new image from the stored original (docs/08 §3). */
    const recrop = async (key: number) => {
      const item = items.current[indexOf(key)];
      const local = item?.local;
      if (!item || !local || preparing) return;
      setPreparing(true);
      let decoded: Decoded | null = null;
      try {
        decoded = await (services.decode ?? decodeImage)(local.blob);
        const crop = await editCrop({
          image: decoded,
          crop: local.crop,
          minCropPx: rules.minCropPx,
          asTile: indexOf(key) === 0,
          title: 'Crop the picture again',
        });
        if (
          !crop ||
          (crop.x === local.crop.x && crop.y === local.crop.y && crop.size === local.crop.size)
        ) {
          return;
        }
        local.crop = crop;
        const thumb = await thumbOf(decoded, crop);
        if (item.localThumb) URL.revokeObjectURL(item.localThumb);
        item.localThumb = thumb;
        item.info = null;
        // Uploaded and accepted: ask for a re-crop. Otherwise upload again with the new crop.
        if (item.imageId !== null && item.state?.phase !== 'failed') {
          launch(item, { kind: 'recrop', imageId: item.imageId }, crop);
        } else {
          item.imageId = null;
          launch(item, { kind: 'upload', blob: local.blob, contentType: local.contentType }, crop);
        }
        changed();
      } catch {
        setNotice('This picture could not be opened again. Remove it and add it again.');
      } finally {
        decoded?.close();
        setPreparing(false);
      }
    };

    // Pasting a picture anywhere on the page adds it.
    useEffect(() => {
      const onPaste = (e: ClipboardEvent) => {
        const files = [...(e.clipboardData?.files ?? [])].filter((f) =>
          f.type.startsWith('image/'),
        );
        if (files.length === 0) return;
        e.preventDefault();
        void addFilesRef.current(files);
      };
      document.addEventListener('paste', onPaste);
      return () => {
        document.removeEventListener('paste', onPaste);
      };
    }, []);

    const openPicker = (replace: number | null) => {
      replaceKey.current = replace;
      const input = fileInput.current;
      if (!input) return;
      input.multiple = replace === null;
      input.value = '';
      input.click();
    };

    const hasFiles = (e: React.DragEvent) => [...e.dataTransfer.types].includes('Files');
    const list = items.current;
    const full = list.length >= max;
    const help = `${formatTypes(types)}, up to ${formatBytes(props.max_bytes)} each, at least ${props.min_crop_px} px on the shorter side. The first picture is the tile; drag or use the arrows to reorder.`;
    // The large picture clips what lies over it.
    const iconButton = 'size-11 focus-ring-inset';

    return (
      <div
        ref={root}
        role="group"
        aria-labelledby={`${id}-label`}
        aria-describedby={`${id}-help${error !== null ? ` ${id}-error` : ''}`}
        data-invalid={error !== null ? true : undefined}
        className={cn(
          'flex flex-col gap-3 rounded-lg outline-offset-4 transition-colors',
          dragOver && 'outline-2 outline-brand outline-dashed',
        )}
        onDragOver={(e) => {
          if (dragKey.current !== null || !hasFiles(e)) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = 'copy';
          setDragOver(true);
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) setDragOver(false);
        }}
        onDrop={(e) => {
          setDragOver(false);
          if (dragKey.current !== null || !hasFiles(e)) return;
          e.preventDefault();
          void addFiles([...e.dataTransfer.files]);
        }}
      >
        <span id={`${id}-label`} className="sr-only">
          {props.label}
        </span>
        {list.length === 0 && (
          // The empty tile itself is the button: as large as the picture that will take its place.
          <button
            type="button"
            id={id}
            ref={bindInput}
            disabled={preparing}
            aria-invalid={error !== null || undefined}
            className="mx-auto flex aspect-square w-full max-w-64 flex-col items-center justify-center gap-3 rounded-tile border-2 border-dashed border-input bg-card text-body font-semibold focus-ring hover:bg-secondary disabled:text-disabled-foreground aria-invalid:border-destructive"
            onClick={() => {
              openPicker(null);
            }}
          >
            {preparing ? (
              <Loading size="lg" className="h-10 items-center" />
            ) : (
              <BuiIcon icon="image" className="size-10 text-brand" />
            )}
            Add a picture
          </button>
        )}
        {list.length > 0 && (
          <ol className="flex flex-col gap-2">
            {list.map((item, index) => {
              const s = item.state;
              const phase = s?.phase ?? 'ready';
              const inFlight = IN_FLIGHT.has(phase);
              // The tile is shown as large as the empty one was; the others are small rows.
              const hero = index === 0;
              const thumb = urlOf(item, hero ? HERO_CSS_PX : THUMB_CSS_PX);
              const status = statusText(item);
              const n = index + 1;
              return (
                <li
                  key={item.key}
                  draggable
                  aria-label={`Picture ${n}${index === 0 ? ' (tile)' : ''}`}
                  className={cn(
                    'flex items-center gap-3',
                    hero &&
                      'relative mx-auto aspect-square w-full max-w-64 overflow-hidden rounded-tile',
                  )}
                  onDragStart={(e) => {
                    dragKey.current = item.key;
                    e.dataTransfer.effectAllowed = 'move';
                    e.dataTransfer.setData('text/plain', String(item.key));
                  }}
                  onDragOver={(e) => {
                    if (dragKey.current === null) return;
                    e.preventDefault();
                    e.dataTransfer.dropEffect = 'move';
                  }}
                  onDrop={(e) => {
                    const key = dragKey.current;
                    dragKey.current = null;
                    if (key === null) return;
                    e.preventDefault();
                    e.stopPropagation();
                    move(key, index);
                  }}
                  onDragEnd={() => {
                    dragKey.current = null;
                  }}
                >
                  <div
                    className={cn(
                      'relative shrink-0 overflow-hidden rounded-tile',
                      hero ? 'size-full' : 'size-14',
                    )}
                    style={{ backgroundColor: item.info?.accent ?? 'var(--muted)' }}
                  >
                    {thumb && (
                      <img src={thumb} alt="" decoding="async" className="size-full object-cover" />
                    )}
                    {(phase === 'processing' ||
                      phase === 'requesting' ||
                      phase === 'completing') && (
                      <span className="absolute inset-0 grid place-items-center bg-black/30 text-white">
                        <Loading size={hero ? 'lg' : 'default'} />
                      </span>
                    )}
                  </div>
                  <div
                    className={cn(
                      'flex min-w-0 flex-col gap-1',
                      hero
                        ? 'absolute inset-x-0 bottom-0 items-center bg-black/70 px-2 py-1.5 text-center empty:hidden'
                        : 'flex-1',
                    )}
                  >
                    {!hero && <span className="text-sm">Picture {n}</span>}
                    {status !== '' && (
                      <span
                        className={cn(
                          'text-xs',
                          hero
                            ? 'text-white'
                            : phase === 'failed'
                              ? 'text-destructive'
                              : 'text-muted-foreground',
                        )}
                        role={phase === 'failed' ? 'alert' : undefined}
                      >
                        {status}
                      </span>
                    )}
                    {phase === 'uploading' && s && (
                      <Progress
                        max={Math.max(1, s.total)}
                        value={s.loaded}
                        squares={5}
                        aria-label={`Uploading picture ${n}`}
                        className="w-24"
                      />
                    )}
                  </div>
                  <div
                    className={cn(
                      'flex shrink-0 items-center',
                      hero && 'absolute top-0 right-0 rounded-bl-lg bg-black/60 text-white',
                    )}
                  >
                    {list.length > 1 && (
                      <>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className={iconButton}
                          aria-label={`Move picture ${n} earlier`}
                          title="Move earlier"
                          disabled={index === 0}
                          onClick={() => {
                            move(item.key, index - 1);
                          }}
                        >
                          <ArrowUp />
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className={iconButton}
                          aria-label={`Move picture ${n} later`}
                          title="Move later"
                          disabled={index === list.length - 1}
                          onClick={() => {
                            move(item.key, index + 1);
                          }}
                        >
                          <ArrowDown />
                        </Button>
                      </>
                    )}
                    {item.local ? (
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className={iconButton}
                        aria-label={`Crop picture ${n} again`}
                        title="Crop again"
                        disabled={inFlight || preparing}
                        onClick={() => void recrop(item.key)}
                      >
                        <BuiIcon icon="edit" />
                      </Button>
                    ) : (
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className={iconButton}
                        aria-label={`Replace picture ${n}`}
                        title="Replace"
                        disabled={preparing}
                        onClick={() => {
                          openPicker(item.key);
                        }}
                      >
                        <BuiIcon icon="image" />
                      </Button>
                    )}
                    {phase === 'failed' && s?.retryable && (
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className={iconButton}
                        aria-label={`Retry picture ${n}`}
                        title="Retry"
                        onClick={() => void item.job?.retry()}
                      >
                        <BuiIcon icon="refresh" />
                      </Button>
                    )}
                    {phase === 'processing' && s?.slow && (
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className={iconButton}
                        aria-label={`Check picture ${n} again`}
                        title="Check again"
                        onClick={() => void item.job?.checkAgain()}
                      >
                        <BuiIcon icon="refresh" />
                      </Button>
                    )}
                    <Button
                      type="button"
                      id={`${id}-remove-${item.key}`}
                      variant="ghost"
                      size="icon"
                      className={iconButton}
                      aria-label={
                        inFlight ? `Cancel uploading picture ${n}` : `Remove picture ${n}`
                      }
                      title={inFlight ? 'Cancel upload' : 'Remove'}
                      onClick={() => {
                        remove(item.key);
                      }}
                    >
                      {inFlight ? <BuiIcon icon="close" /> : <BuiIcon icon="delete" />}
                    </Button>
                  </div>
                </li>
              );
            })}
          </ol>
        )}
        <div className="flex min-h-8 flex-wrap items-center justify-center gap-x-2 text-xs text-muted-foreground pointer-coarse:min-h-11">
          {list.length > 0 && (
            <Button
              type="button"
              id={id}
              ref={bindInput}
              variant="ghost"
              size="sm"
              disabled={full || preparing}
              aria-invalid={error !== null || undefined}
              onClick={() => {
                openPicker(null);
              }}
            >
              <BuiIcon icon="add" />
              Add another picture
            </Button>
          )}
          {removed.current ? (
            <>
              {list.length === 0 && <span>Picture removed.</span>}
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={preparing}
                onClick={undoRemove}
              >
                <BuiIcon icon="undo" />
                Undo
              </Button>
            </>
          ) : (
            <span>
              {list.length > 0
                ? `${list.length} of ${max}`
                : `Up to ${max} ${max === 1 ? 'picture' : 'pictures'}`}
            </span>
          )}
        </div>
        <input
          ref={fileInput}
          type="file"
          className="sr-only"
          tabIndex={-1}
          aria-hidden="true"
          accept={types.join(',')}
          multiple
          onChange={(e) => {
            const files = [...(e.target.files ?? [])];
            const replace = replaceKey.current;
            replaceKey.current = null;
            e.target.value = '';
            void addFiles(files, replace);
          }}
        />
        {/* Read aloud; on screen a file that does not fit says why (`checkFile`). */}
        <p id={`${id}-help`} className="sr-only">
          {help}
        </p>
        {error !== null && <FieldError id={`${id}-error`}>{error}</FieldError>}
        {notice && (
          <p className="text-sm text-destructive" role="alert">
            {notice}
          </p>
        )}
        <p className="sr-only" aria-live="polite">
          {announcement}
        </p>
        {cropDialog.dialog}
      </div>
    );
  };
}
