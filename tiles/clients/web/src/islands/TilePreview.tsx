/**
 * `tile_preview` island (bui/docs/server-driven-ui.md §4.2): a tile drawn the way the wall draws it —
 * the accent colour as the base, the square picture covering it once loaded. DOM layers rather than a
 * second WebGL context (one context per page stays the budget).
 *
 * `live`: before the form is saved, the preview follows the islands of its form (`form-link.ts`):
 * - picture: `image_upload`'s first picture (its processed variant, or the local crop while it
 *   uploads); no pictures → accent only;
 * - colour: the `colour_picker`'s value when the form has one, else the tile picture's accent
 *   (docs/08 §4), else the prop; a plain `accent_color` text field is followed too;
 * - title: a `title` text input of the form, shown under the tile and used as its label.
 */
import { useEffect, useRef, useState } from 'react';
import { safeColour, safeMediaUrl, type IslandProps } from '@ehsandar/bui';
import { EMPTY_TILE_COLOUR } from '../grid/renderer';
import { currentIslandFields, linkScope, onIslandField, type IslandField } from './form-link';

export interface TilePreviewProps {
  readonly accent_color: string;
  readonly image_url?: string | null;
  readonly alt: string;
  readonly live?: boolean;
}

/** The form field a live preview follows for its colour when there is no colour picker island. */
export const LIVE_COLOUR_FIELD = 'accent_color';
/** The form field a live preview follows for its title. */
export const LIVE_TITLE_FIELD = 'title';

export interface LiveState {
  /** `undefined` = no `image_upload` seen: keep the prop. */
  readonly image?: string | null;
  readonly imageAccent?: string | null;
  /** `undefined` = no colour picker seen. */
  readonly pickerColour?: string | null;
  readonly typedColour?: string | null;
  readonly title?: string | null;
}

/** What a live preview draws, from its props and what it has seen in the form. */
export function resolvePreview(
  props: { accent_color: string; image_url?: string | null; alt: string },
  live: LiveState,
): { accent: string; image: string | null; label: string } {
  const accent =
    (live.pickerColour !== undefined ? live.pickerColour : null) ??
    live.typedColour ??
    (live.image !== undefined ? live.imageAccent : null) ??
    safeColour(props.accent_color) ??
    EMPTY_TILE_COLOUR;
  const image = live.image !== undefined ? live.image : safeMediaUrl(props.image_url);
  const title = live.title?.trim() ?? '';
  return { accent, image, label: title === '' ? props.alt : title };
}

function followed(live: LiveState, f: IslandField): LiveState {
  if (f.kind === 'image_upload') {
    const url = f.tile?.url ?? null;
    return {
      ...live,
      image: safeMediaUrl(url) ?? (url?.startsWith('blob:') ? url : null),
      imageAccent: f.tile?.accent ?? null,
    };
  }
  return { ...live, pickerColour: f.colour };
}

export function TilePreview({ props }: IslandProps<TilePreviewProps>) {
  const root = useRef<HTMLElement | null>(null);
  const [live, setLive] = useState<LiveState>({});
  const [loadedImage, setLoadedImage] = useState<string | null>(null);
  const isLive = props.live === true;

  useEffect(() => {
    const el = root.current;
    if (!isLive || !el) return undefined;
    const scope = linkScope(el);
    const title = scope.querySelector<HTMLInputElement>(`input[name="${LIVE_TITLE_FIELD}"]`);
    setLive((l) => {
      let next = currentIslandFields(scope).reduce(followed, l);
      if (title) next = { ...next, title: title.value };
      return next;
    });
    const unlink = onIslandField(scope, (f) => {
      setLive((l) => followed(l, f));
    });
    const onInput = (e: Event) => {
      const t = e.target as HTMLInputElement | null;
      if (t?.name === LIVE_COLOUR_FIELD) {
        const c = safeColour(t.value);
        if (c) setLive((l) => ({ ...l, typedColour: c }));
      } else if (t?.name === LIVE_TITLE_FIELD) {
        setLive((l) => ({ ...l, title: t.value }));
      }
    };
    scope.addEventListener('input', onInput);
    return () => {
      unlink();
      scope.removeEventListener('input', onInput);
    };
  }, [isLive]);

  const { accent, image, label } = resolvePreview(props, live);
  const showTitle = isLive && live.title !== undefined && label !== '';
  return (
    <figure ref={root} className="flex flex-col items-start gap-2">
      <div
        role="img"
        aria-label={label}
        className="relative size-48 overflow-hidden rounded-tile border border-black/20"
        style={{ backgroundColor: accent }}
      >
        {image && (
          <img
            src={image}
            alt=""
            decoding="async"
            className="absolute inset-0 size-full object-cover transition-opacity"
            style={{ opacity: loadedImage === image ? 1 : 0 }}
            onLoad={() => {
              setLoadedImage(image);
            }}
          />
        )}
      </div>
      {showTitle && <figcaption className="text-sm font-medium">{label}</figcaption>}
    </figure>
  );
}
