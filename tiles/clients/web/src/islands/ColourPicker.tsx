/**
 * `colour_picker` island (bui/docs/server-driven-ui.md §4.2): writes `#RRGGBB` (upper case) into the
 * enclosing form under `name`.
 *
 * - A hex field (lenient: `#abc`, `aabbcc` are accepted and normalised on blur).
 * - Suggested swatches: the accents of the form's pictures (tile first; from `image_upload`, see
 *   `form-link.ts`) and the value the screen arrived with.
 * - A saturation/value area (a focusable 2-D slider: arrow keys, Shift for bigger steps, pointer drag)
 *   and a hue slider, inside a disclosure so the common case stays compact.
 */
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { useField, type IslandProps } from '@ehsandar/bui';
import { Field, FieldError, FieldLabel } from '@ehsandar/bui/components/ui/field';
import { Input } from '@ehsandar/bui/components/ui/input';
import { hexToHsv, hsvToHex, hueColour, normaliseHex, type Hsv } from './colour';
import {
  bindIslandField,
  currentIslandFields,
  emitIslandField,
  linkScope,
  onIslandField,
  type IslandField,
} from './form-link';

export interface ColourPickerProps {
  readonly name: string;
  readonly label: string;
  readonly value?: string | null;
  readonly required?: boolean;
}

/** Arrow-key steps of the saturation/value area (share of the range); Shift: the larger one. */
const AREA_STEP = 0.01;
const AREA_STEP_FAST = 0.1;

export const COLOUR_REQUIRED = 'Choose a colour.';
export const COLOUR_INVALID = 'Use a colour like #1A2B3C.';

/** The message for what is typed, or `null` when it is fine. */
export function checkColour(text: string, required: boolean): string | null {
  const typed = text.trim();
  if (typed !== '' && normaliseHex(typed) === null) return COLOUR_INVALID;
  if (required && typed === '') return COLOUR_REQUIRED;
  return null;
}

const clamp = (x: number): number => Math.min(1, Math.max(0, x));
const pct = (x: number): string => `${Math.round(x * 100)}%`;

export function ColourPicker({ props }: IslandProps<ColourPickerProps>) {
  const id = useId();
  const initial = typeof props.value === 'string' ? normaliseHex(props.value) : null;
  // The form submits the text: a valid colour normalised, or what was typed (the server reports it).
  const {
    value: text,
    setValue: setText,
    error,
    bindInput,
  } = useField<string>(props.name, initial ?? '', (t) => checkColour(t, props.required === true));
  // HSV keeps the hue while the colour is grey.
  const [hsv, setHsvState] = useState<Hsv | null>(() => (initial ? hexToHsv(initial) : null));
  const [suggestions, setSuggestions] = useState<readonly string[]>([]);
  const root = useRef<HTMLDivElement | null>(null);
  const dragging = useRef(false);
  const colour = hsv ? hsvToHex(hsv) : null;
  const current = useRef<IslandField>({ kind: 'colour_picker', name: props.name, colour });
  useLayoutEffect(() => {
    current.current = { kind: 'colour_picker', name: props.name, colour };
  });

  const setHsv = (next: Hsv) => {
    setHsvState(next);
    setText(hsvToHex(next));
  };

  // Publish the colour to the form (the live tile preview follows it); learn the pictures' accents.
  useEffect(() => {
    const el = root.current;
    if (!el) return undefined;
    const unbind = bindIslandField(el, () => current.current);
    const scope = linkScope(el);
    const follow = (f: IslandField) => {
      if (f.kind !== 'image_upload') return;
      const list = [...f.accents];
      if (initial && !list.includes(initial)) list.push(initial);
      setSuggestions(list);
    };
    currentIslandFields(scope).forEach(follow);
    const unlink = onIslandField(scope, follow);
    return () => {
      unbind();
      unlink();
    };
  }, [initial]);

  useEffect(() => {
    if (root.current) emitIslandField(root.current, current.current);
  }, [colour]);

  const areaFromPointer = (e: React.PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    if (!(r.width > 0 && r.height > 0)) return;
    setHsv({
      h: hsv?.h ?? 0,
      s: clamp((e.clientX - r.left) / r.width),
      v: clamp(1 - (e.clientY - r.top) / r.height),
    });
  };

  const onAreaKey = (e: React.KeyboardEvent) => {
    const cur = hsv ?? { h: 0, s: 0, v: 0 };
    const step = e.shiftKey ? AREA_STEP_FAST : AREA_STEP;
    const next: Record<string, Hsv> = {
      ArrowRight: { ...cur, s: clamp(cur.s + step) },
      ArrowLeft: { ...cur, s: clamp(cur.s - step) },
      ArrowUp: { ...cur, v: clamp(cur.v + step) },
      ArrowDown: { ...cur, v: clamp(cur.v - step) },
      Home: { ...cur, s: 0 },
      End: { ...cur, s: 1 },
      PageUp: { ...cur, v: 1 },
      PageDown: { ...cur, v: 0 },
    };
    const hit = next[e.key];
    if (!hit) return;
    e.preventDefault();
    setHsv(hit);
  };

  const shown = hsv ?? { h: 0, s: 0, v: 0 };
  return (
    <Field ref={root} data-invalid={error !== null ? true : undefined}>
      <FieldLabel htmlFor={id}>{props.label}</FieldLabel>
      <div className="flex items-center gap-2">
        <span
          aria-hidden="true"
          className="size-9 shrink-0 rounded-md border"
          style={{ backgroundColor: colour ?? 'transparent' }}
        />
        <Input
          id={id}
          ref={bindInput}
          className="w-32 font-mono uppercase"
          autoCapitalize="characters"
          autoComplete="off"
          spellCheck={false}
          maxLength={7}
          placeholder="#RRGGBB"
          value={text}
          required={props.required === true}
          aria-invalid={error !== null || undefined}
          aria-describedby={error !== null ? `${id}-error` : undefined}
          onChange={(e) => {
            const typed = e.target.value;
            setText(typed);
            const hex = normaliseHex(typed);
            if (hex) setHsvState(hexToHsv(hex, hsv?.h ?? 0));
            else if (typed.trim() === '') setHsvState(null);
          }}
          onBlur={() => {
            const hex = normaliseHex(text);
            if (hex) setText(hex);
          }}
        />
      </div>
      {suggestions.length > 0 && (
        <div role="group" aria-label="Suggested colours" className="flex flex-wrap gap-2">
          {suggestions.map((s, i) => (
            <button
              key={s}
              type="button"
              title={s}
              aria-label={`${i === 0 && s !== initial ? 'From the tile picture' : 'Suggested'} ${s}`}
              aria-pressed={s === colour}
              className="size-8 cursor-pointer rounded-md border aria-pressed:ring-[3px] aria-pressed:ring-ring/50"
              style={{ backgroundColor: s }}
              onClick={() => {
                const next = hexToHsv(s, hsv?.h ?? 0);
                if (next) setHsv(next);
              }}
            />
          ))}
        </div>
      )}
      <details className="text-sm">
        <summary className="cursor-pointer text-muted-foreground">More colours</summary>
        <div className="mt-3 flex flex-col gap-3">
          <div
            tabIndex={0}
            role="slider"
            aria-label="Saturation and brightness"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(shown.s * 100)}
            aria-valuetext={`Saturation ${pct(shown.s)}, brightness ${pct(shown.v)}`}
            className="relative h-40 w-full cursor-crosshair touch-none rounded-md outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
            style={{
              backgroundColor: hueColour(shown.h),
              backgroundImage:
                'linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, transparent)',
            }}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              e.currentTarget.focus();
              dragging.current = true;
              areaFromPointer(e);
            }}
            onPointerMove={(e) => {
              if (dragging.current) areaFromPointer(e);
            }}
            onPointerUp={() => {
              dragging.current = false;
            }}
            onPointerCancel={() => {
              dragging.current = false;
            }}
            onKeyDown={onAreaKey}
          >
            <span
              aria-hidden="true"
              className="pointer-events-none absolute size-4 -translate-x-1/2 translate-y-1/2 rounded-full border-2 border-white shadow"
              style={{ left: pct(shown.s), bottom: pct(shown.v) }}
            />
          </div>
          <label className="flex items-center gap-3">
            <span className="w-10 text-muted-foreground">Hue</span>
            <input
              type="range"
              min={0}
              max={359}
              step={1}
              value={Math.round(shown.h)}
              aria-label="Hue"
              className="flex-1"
              onChange={(e) => {
                setHsv({ ...shown, h: Number(e.target.value) });
              }}
            />
          </label>
        </div>
      </details>
      {error !== null && <FieldError id={`${id}-error`}>{error}</FieldError>}
    </Field>
  );
}
