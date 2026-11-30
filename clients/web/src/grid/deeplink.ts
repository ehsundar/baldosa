/**
 * Deep links `/@{x},{y}` (docs/03-grid-and-rendering.md §7.2). The path must be exactly `/@`, an
 * integer, `,`, an integer; query and fragment are removed by the caller. Coordinates are returned as
 * written; canonicalise them with the current bounds.
 */
import type { Tile } from './math';
import { parseI32 } from './math';

const PREFIX = '/@';

export function parseDeepLink(path: string): Tile | null {
  if (!path.startsWith(PREFIX)) return null;
  const parts = path.slice(PREFIX.length).split(',');
  if (parts.length !== 2) return null;
  const x = parseI32(parts[0] ?? '');
  const y = parseI32(parts[1] ?? '');
  return x === null || y === null ? null : { x, y };
}

export function formatDeepLink(x: number, y: number): string {
  return `${PREFIX}${x},${y}`;
}
