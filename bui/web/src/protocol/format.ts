/**
 * Native formatting of typed values (bui/docs/server-driven-ui.md §11): coins, integers, instants and
 * colours are sent as data and formatted here with the platform's locale APIs.
 */
import type { Theme } from './types';

type CoinTokens = Theme['coin'];

/** U+2212 MINUS SIGN, as typeset for negative amounts. */
const MINUS = '−';

function locale(): string | undefined {
  return typeof navigator === 'undefined' ? undefined : navigator.language;
}

export function formatInteger(value: number): string {
  return new Intl.NumberFormat(locale(), { maximumFractionDigits: 0 }).format(Math.abs(value));
}

const COMPACT = [
  [1_000_000, 'm'],
  [1000, 'k'],
] as const;

/** A count for people: exact below 1,000, then `1.2k` and `3.4m`, never rounded up. */
export function formatCount(value: number): string {
  for (const [size, unit] of COMPACT) {
    if (value < size) continue;
    const tenths = Math.floor((value / size) * 10) / 10;
    return `${new Intl.NumberFormat(locale(), { maximumFractionDigits: 1 }).format(tenths)}${unit}`;
  }
  return formatNumber(value);
}

export function formatNumber(value: number): string {
  const s = formatInteger(value);
  return value < 0 ? `${MINUS}${s}` : s;
}

export interface FormattedCoins {
  /** Visible text, e.g. `+300 coins`. */
  readonly text: string;
  /** Accessible name, e.g. `plus 300 coins`. */
  readonly label: string;
}

/**
 * `300 coins`, `+300 coins` (signed), `−120 coins`, `1 coin`: the noun, since a symbol such as `¢` reads
 * as money. `coin.symbol` is for small screens (mosaic).
 */
export function formatCoins(amount: number, coin: CoinTokens, signed = false): FormattedCoins {
  const abs = formatInteger(amount);
  const sign = amount < 0 ? MINUS : signed && amount > 0 ? '+' : '';
  const name = Math.abs(amount) === 1 ? coin.name_singular : coin.name_plural;
  const spoken = amount < 0 ? 'minus ' : signed && amount > 0 ? 'plus ' : '';
  return { text: `${sign}${abs} ${name}`, label: `${spoken}${abs} ${name}` };
}

export type DateStyle = 'date' | 'date_time' | 'relative' | 'time';

const RELATIVE_UNITS: readonly [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 365 * 24 * 3600],
  ['month', 30 * 24 * 3600],
  ['week', 7 * 24 * 3600],
  ['day', 24 * 3600],
  ['hour', 3600],
  ['minute', 60],
  ['second', 1],
];

/** Formats an RFC 3339 instant in the device time zone; unparseable values are shown as written. */
export function formatDateTime(value: string, style: DateStyle, now: number = Date.now()): string {
  const ms = Date.parse(value);
  if (Number.isNaN(ms)) return value;
  if (style === 'time') return formatTime(value);
  if (style === 'relative') {
    const diffSecs = Math.round((ms - now) / 1000);
    const rtf = new Intl.RelativeTimeFormat(locale(), { numeric: 'auto' });
    for (const [unit, secs] of RELATIVE_UNITS) {
      if (Math.abs(diffSecs) >= secs || unit === 'second') {
        return rtf.format(Math.round(diffSecs / secs), unit);
      }
    }
  }
  const options: Intl.DateTimeFormatOptions =
    style === 'date'
      ? { day: 'numeric', month: 'short', year: 'numeric' }
      : { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit' };
  return new Intl.DateTimeFormat(locale(), options).format(new Date(ms));
}

/** The time of day where the reader is ("09:05"); what is not a time stays as it is. */
export function formatTime(value: string): string {
  const ms = Date.parse(value);
  if (Number.isNaN(ms)) return value;
  return new Intl.DateTimeFormat(locale(), { hour: '2-digit', minute: '2-digit' }).format(ms);
}

/** Up to two initials from a display name ("Ana Pérez" → "AP"). */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/u).filter(Boolean);
  const first = words[0];
  if (first === undefined) return '?';
  const pick = (w: string): string => (Array.from(w)[0] ?? '').toLocaleUpperCase();
  const last = words.length > 1 ? words[words.length - 1] : undefined;
  return pick(first) + (last === undefined ? '' : pick(last));
}

const HEX_COLOUR = /^#[0-9A-Fa-f]{6}$/u;

/** A `#RRGGBB` colour, upper-cased; anything else is rejected (never reaches CSS). */
export function safeColour(value: unknown): string | null {
  return typeof value === 'string' && HEX_COLOUR.test(value) ? value.toUpperCase() : null;
}

/** The host of an `https` URL without `www.` (for "open this link?" prompts). */
export function urlHost(url: string): string {
  try {
    return new URL(url).host.replace(/^www\./u, '');
  } catch {
    return url;
  }
}
