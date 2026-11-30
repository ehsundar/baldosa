/**
 * Colour conversion for the `colour_picker` island. The picker edits HSV (hue slider + saturation /
 * value area) and writes `#RRGGBB` in upper case (the BUI `Colour` format, docs/12 §4.2).
 */

export interface Rgb {
  readonly r: number;
  readonly g: number;
  readonly b: number;
}

/** Hue in degrees `[0, 360)`, saturation and value in `[0, 1]`. */
export interface Hsv {
  readonly h: number;
  readonly s: number;
  readonly v: number;
}

const HEX6 = /^#?([0-9a-f]{6})$/iu;
const HEX3 = /^#?([0-9a-f]{3})$/iu;

/**
 * Lenient hex input → `#RRGGBB` (upper case): accepts `#abc`, `abc`, `#aabbcc`, `aabbcc` and
 * surrounding whitespace; anything else is `null`.
 */
export function normaliseHex(input: string): string | null {
  const t = input.trim();
  const six = HEX6.exec(t);
  if (six?.[1]) return `#${six[1].toUpperCase()}`;
  const three = HEX3.exec(t);
  if (three?.[1]) {
    return `#${three[1].replace(/./gu, (c) => c + c).toUpperCase()}`;
  }
  return null;
}

export function hexToRgb(hex: string): Rgb | null {
  const n = normaliseHex(hex);
  if (!n) return null;
  const v = Number.parseInt(n.slice(1), 16);
  return { r: (v >> 16) & 0xff, g: (v >> 8) & 0xff, b: v & 0xff };
}

const byte = (v: number): number => Math.min(255, Math.max(0, Math.round(v)));

export function rgbToHex({ r, g, b }: Rgb): string {
  return `#${[r, g, b]
    .map((c) => byte(c).toString(16).padStart(2, '0'))
    .join('')
    .toUpperCase()}`;
}

export function rgbToHsv({ r, g, b }: Rgb): Hsv {
  const rn = byte(r) / 255;
  const gn = byte(g) / 255;
  const bn = byte(b) / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const d = max - min;
  let h = 0;
  if (d > 0) {
    if (max === rn) h = 60 * (((gn - bn) / d) % 6);
    else if (max === gn) h = 60 * ((bn - rn) / d + 2);
    else h = 60 * ((rn - gn) / d + 4);
  }
  if (h < 0) h += 360;
  return { h, s: max === 0 ? 0 : d / max, v: max };
}

export function hsvToRgb({ h, s, v }: Hsv): Rgb {
  const hh = (((h % 360) + 360) % 360) / 60;
  const ss = Math.min(1, Math.max(0, s));
  const vv = Math.min(1, Math.max(0, v));
  const c = vv * ss;
  const x = c * (1 - Math.abs((hh % 2) - 1));
  const m = vv - c;
  const [r, g, b] =
    hh < 1
      ? [c, x, 0]
      : hh < 2
        ? [x, c, 0]
        : hh < 3
          ? [0, c, x]
          : hh < 4
            ? [0, x, c]
            : hh < 5
              ? [x, 0, c]
              : [c, 0, x];
  return { r: byte((r + m) * 255), g: byte((g + m) * 255), b: byte((b + m) * 255) };
}

export function hsvToHex(hsv: Hsv): string {
  return rgbToHex(hsvToRgb(hsv));
}

/** HSV of a hex colour; `hueHint` is kept when the colour has no hue of its own (grey, black). */
export function hexToHsv(hex: string, hueHint = 0): Hsv | null {
  const rgb = hexToRgb(hex);
  if (!rgb) return null;
  const hsv = rgbToHsv(rgb);
  return hsv.s === 0 || hsv.v === 0 ? { ...hsv, h: hueHint } : hsv;
}

/** Fully saturated, full-value colour of a hue (the background of the saturation/value area). */
export function hueColour(h: number): string {
  return hsvToHex({ h, s: 1, v: 1 });
}
