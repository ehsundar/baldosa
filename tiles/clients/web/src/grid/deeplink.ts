/**
 * Deep links `/@{x},{y}` and `/@{x},{y},{z}z` (tiles/docs/grid-and-rendering.md §7.2). The path must be
 * exactly `/@`, an integer, `,`, an integer, and optionally `,` and the zoom (tile size in dp: digits
 * then `z`, 1–99999); query and fragment are removed by the caller. Coordinates are returned as
 * written; canonicalise them with the current bounds.
 */
import type { Tile } from './math';
import { parseI32 } from './math';

const PREFIX = '/@';

/** Largest zoom a link carries (dp per tile): link grammar, not a cap; the camera clamps it. */
export const MAX_DEEP_LINK_ZOOM_DP = 99_999;

export interface DeepLink extends Tile {
  /** Tile size in dp, or `null` when the link has no zoom. */
  readonly zoom_dp: number | null;
}

const ZOOM_RE = /^[0-9]+z$/;

function parseZoom(text: string): number | null {
  if (!ZOOM_RE.test(text)) return null;
  const digits = text.slice(0, -1).replace(/^0+(?=[0-9])/, '');
  if (digits.length > 5) return null;
  const z = Number(digits);
  return z >= 1 && z <= MAX_DEEP_LINK_ZOOM_DP ? z : null;
}

export function parseDeepLink(path: string): DeepLink | null {
  if (!path.startsWith(PREFIX)) return null;
  const parts = path.slice(PREFIX.length).split(',');
  if (parts.length !== 2 && parts.length !== 3) return null;
  const x = parseI32(parts[0] ?? '');
  const y = parseI32(parts[1] ?? '');
  if (x === null || y === null) return null;
  if (parts.length === 2) return { x, y, zoom_dp: null };
  const zoom_dp = parseZoom(parts[2] ?? '');
  return zoom_dp === null ? null : { x, y, zoom_dp };
}

/**
 * Parses `location.pathname`, which may arrive percent-encoded: a host or proxy may rewrite `/@3,4` to
 * `/%403%2C4` (Cloudflare's static hosting did, before the web app moved to our own server). Decodes, then applies the contract grammar of
 * {@link parseDeepLink} (which itself never decodes). A malformed escape is not a deep link.
 */
export function parseDeepLinkPath(pathname: string): DeepLink | null {
  let path: string;
  try {
    path = decodeURIComponent(pathname);
  } catch {
    return null;
  }
  return parseDeepLink(path);
}

/** `/@x,y`, plus `,{z}z` when a zoom is given (rounded and clamped to 1–99999 dp). */
export function formatDeepLink(x: number, y: number, zoomDp: number | null = null): string {
  if (zoomDp === null) return `${PREFIX}${x},${y}`;
  const z = Math.min(Math.max(Math.round(zoomDp), 1), MAX_DEEP_LINK_ZOOM_DP);
  return `${PREFIX}${x},${y},${z}z`;
}
