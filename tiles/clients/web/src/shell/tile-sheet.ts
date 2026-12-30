/**
 * The tile sheet (bui/docs/server-driven-ui.md §3, tiles/docs/published-content.md §4, ADR-0029):
 *
 * - Occupied tile: the ad's view from the CMS, `GET /v1/ui/screens/content/documents/{listing}` (the
 *   gateway's `cms_content` mount; a listing's id is its ad's id), shown as the tile's sheet, plus —
 *   when signed in — the viewer-specific part `GET /v1/ui/screens/tile/{x}/{y}/actions`. When the
 *   CMS cannot answer, the pre-built public screen `l/{listing}/r{rev}.bui-{major}.json` from the
 *   bucket (`listing` and `rev` from the chunk tile, `major` from `world.json` `bui_baseline`).
 * - Empty tile: a native "empty tile" body plus the actions part (which offers "Put your picture here", or
 *   sign-in for visitors). A tile that is paid for but shows no ad is empty on the wall too: its part
 *   has a `body` that says whose it is, shown instead of the native one.
 * - Occupied tile whose sheet is missing (`404`: a listing published before M2 and not republished
 *   since): a minimal native sheet from the chunk tile (picture with the accent as placeholder, and
 *   title) plus the actions part, until `baldosa tiles admin publish --all` writes the sheet.
 *
 * A part is an ordinary screen: its `toolbar` items are appended to the sheet's, its `footer` replaces
 * the sheet's, its `refresh.keys` are added, its `body` comes after the sheet's (on an empty tile it replaces
 * it), and its presentation is ignored.
 */
import { HttpError, fetchPublicScreen, type ApiClient } from '../api';
import { BUI_VERSION, type Component, type Screen } from '@ehsandar/bui';

/** BUI major version of the pre-built public tile sheet when `world.json` does not say. */
export const BUI_MAJOR = 1;
import type { ChunkTile } from '../grid/docs';
import type { Tile } from '../grid/math';
import type { ListingDocument } from '../gen/public/listing';

export interface TileRef {
  readonly x: number;
  readonly y: number;
  /** The chunk's tile, or `null` when the tile is empty. */
  readonly tile: ChunkTile | null;
  /** It shows nothing, but it is not free. */
  readonly taken?: boolean;
  /** A free tile next to it, for a visitor whom a link brought here. */
  readonly beside?: Tile | null;
}

export function tileRoute(x: number, y: number): string {
  return `/tile/${x}/${y}`;
}

const TILE_ROUTE = /^\/tile\/(-?\d+)\/(-?\d+)$/u;

/** `/tile/{x}/{y}` → coordinates, else `null`. */
export function parseTileRoute(path: string): { x: number; y: number } | null {
  const m = TILE_ROUTE.exec(path);
  if (!m) return null;
  const x = Number(m[1]);
  const y = Number(m[2]);
  return Number.isSafeInteger(x) && Number.isSafeInteger(y) ? { x, y } : null;
}

/** BUI major version from `world.json` `bui_baseline` (`"1.0"` → 1). */
export function buiMajor(baseline: string | null | undefined): number {
  const m = /^(\d+)\./u.exec(baseline ?? '');
  const n = m ? Number(m[1]) : NaN;
  return Number.isSafeInteger(n) && n > 0 ? n : BUI_MAJOR;
}

export function publicTileUrl(cdnBaseUrl: string, tile: ChunkTile, major: number): string {
  return `${cdnBaseUrl}/l/${encodeURIComponent(tile.listing)}/r${tile.rev}.bui-${major}.json`;
}

/** The owner's part: its body stands in place of what everybody sees (`tile::OWN_TILE` on the server). */
const OWN_TILE = 'own_tile';
const EDIT_ROUTE = /^\/content\/documents\/[^/]+\/edit$/u;

/** The navigation target of a toolbar item, if it has one. */
function navigatesTo(c: Component): string | null {
  const action = (c as { action?: { type?: string; route?: string } }).action;
  return action?.type === 'navigate' && typeof action.route === 'string' ? action.route : null;
}

/**
 * Merges a viewer-specific part into a sheet (body and toolbar appended, footer replaced, keys added). A part's
 * toolbar item that goes where one of the sheet's already goes is dropped. On one's own tile the part's body
 * replaces the sheet's, and Edit stands in its footer only.
 */
export function mergePart(sheet: Screen, part: Screen | null): Screen {
  if (!part) return sheet;
  const keys = [...(sheet.refresh?.keys ?? [])];
  for (const k of part.refresh?.keys ?? []) if (!keys.includes(k)) keys.push(k);
  const routes = new Set((sheet.toolbar ?? []).map(navigatesTo).filter((r) => r !== null));
  const extra = (part.toolbar ?? []).filter((c) => {
    const r = navigatesTo(c);
    return r === null || !routes.has(r);
  });
  const own = part.id === OWN_TILE;
  const kept = (sheet.toolbar ?? []).filter((c) => !own || !EDIT_ROUTE.test(navigatesTo(c) ?? ''));
  const toolbar: Component[] = [...kept, ...extra];
  const body = own ? (part.body ?? []) : [...(sheet.body ?? []), ...(part.body ?? [])];
  const merged: Screen = { ...sheet, body, toolbar, footer: part.footer ?? [] };
  if (keys.length > 0 || sheet.refresh) {
    merged.refresh = { ...(sheet.refresh ?? {}), keys };
  }
  return merged;
}

/** The native body of an empty tile; the actions part adds the buttons, or says more about a taken one. */
export function emptyTileSheet(x: number, y: number, taken = false): Screen {
  return {
    bui: BUI_VERSION,
    id: 'tile',
    route: tileRoute(x, y),
    presentation: 'sheet',
    title: `Tile ${x}, ${y}`,
    detents: ['medium', 'large'],
    refresh: { keys: [`tile:${x}:${y}`] },
    body: [
      taken
        ? { type: 'empty_state', icon: 'lock', title: 'This tile is taken' }
        : {
            type: 'empty_state',
            icon: 'grid',
            title: 'This tile is free',
          },
    ],
  };
}

/**
 * A native sheet for an occupied tile whose pre-built sheet is missing: the tile picture (accent as
 * placeholder) and title from the chunk tile. `imagePx` is the largest image variant
 * (`limits.images.variant_sizes_px`).
 */
export function fallbackTileSheet(
  x: number,
  y: number,
  tile: ChunkTile,
  cdnBaseUrl: string,
  imagePx: number,
): Screen {
  return {
    bui: BUI_VERSION,
    id: 'tile',
    route: tileRoute(x, y),
    presentation: 'sheet',
    title: tile.title,
    detents: ['medium', 'large'],
    refresh: { keys: [`tile:${x}:${y}`, `listing:${tile.listing}`] },
    body: [
      {
        type: 'image',
        url: `${cdnBaseUrl}/i/${encodeURIComponent(tile.image)}/${imagePx}.webp`,
        alt: tile.title,
        aspect: 'square',
        placeholder: tile.accent,
      },
      { type: 'text', text: tile.title, style: 'title' },
    ],
  };
}

/** The CMS route of the ad a tile shows. */
export function adRoute(tile: ChunkTile): string {
  return `/content/documents/${encodeURIComponent(tile.listing)}`;
}

/** The CMS's view of an ad, as the sheet of the tile at (x, y). */
export function asTileSheet(x: number, y: number, tile: ChunkTile, view: Screen): Screen {
  const keys = [`tile:${x}:${y}`, `listing:${tile.listing}`];
  for (const k of view.refresh?.keys ?? []) if (!keys.includes(k)) keys.push(k);
  return {
    ...view,
    id: 'tile',
    route: tileRoute(x, y),
    presentation: 'sheet',
    detents: ['medium', 'large'],
    refresh: { ...(view.refresh ?? {}), keys },
  };
}

export interface TileSheetDeps {
  readonly api: ApiClient;
  readonly fetchFn: typeof fetch;
  readonly cdnBaseUrl: string;
  readonly major: number;
  readonly signedIn: boolean;
  /** The tile's own link, to share. */
  readonly shareUrl: string;
  /** Largest image variant in px (`limits.images.variant_sizes_px`), for the fallback sheet. */
  readonly imagePx: number;
}

/** Loads (and merges) the sheet for a tile. The public part failing is an error; the API part is optional. */
export async function loadTileSheet(ref: TileRef, deps: TileSheetDeps): Promise<Screen> {
  const actionsRoute = `${tileRoute(ref.x, ref.y)}/actions`;
  const part = async (): Promise<Screen | null> => {
    try {
      const res = await deps.api.screen(actionsRoute);
      return res.kind === 'screen' ? res.screen : null;
    } catch (err) {
      console.warn('tiles: tile actions failed', err);
      return null;
    }
  };
  if (!ref.tile) {
    const actions = await part();
    const sheet = mergePart(emptyTileSheet(ref.x, ref.y, ref.taken), actions);
    return actions?.body?.length ? { ...sheet, body: actions.body } : sheet;
  }
  const tile = ref.tile;
  const bucket = (): Promise<Screen> =>
    fetchPublicScreen(deps.fetchFn, publicTileUrl(deps.cdnBaseUrl, tile, deps.major)).catch(
      (err: unknown) => {
        if (err instanceof HttpError && err.status === 404) {
          console.warn('tiles: no published tile sheet; showing the chunk tile', tile.listing);
          return fallbackTileSheet(ref.x, ref.y, tile, deps.cdnBaseUrl, deps.imagePx);
        }
        throw err;
      },
    );
  const sheet = deps.api
    .screen(adRoute(tile))
    .then((res) => {
      if (res.kind !== 'screen') throw new Error('no screen');
      return asTileSheet(ref.x, ref.y, tile, res.screen);
    })
    .catch((err: unknown) => {
      console.warn('tiles: the ad could not be loaded from the CMS', tile.listing, err);
      return bucket();
    });
  const [loaded, actions, until] = await Promise.all([
    sheet,
    deps.signedIn ? part() : Promise.resolve(null),
    litUntil(deps, tile),
  ]);
  const shown = withShare(withUntil(loaded, until), deps.shareUrl);
  const merged = mergePart(shown, actions);
  return ref.beside ? besideSheet(merged, ref.beside) : merged;
}

/** The day its light goes out, from the published tile (`l/{listing}/r{rev}.json`); `null` when unknown. */
async function litUntil(deps: TileSheetDeps, tile: ChunkTile): Promise<Date | null> {
  const url = `${deps.cdnBaseUrl}/l/${encodeURIComponent(tile.listing)}/r${tile.rev}.json`;
  try {
    const res = await deps.fetchFn(url);
    const until = res.ok ? ((await res.json()) as Partial<ListingDocument>).rented_until : null;
    const date = until ? new Date(until) : null;
    return date && !Number.isNaN(date.getTime()) ? date : null;
  } catch {
    return null;
  }
}

type OwnerRow = Extract<Component, { type: 'row' }>;

/** The row of the person whose tile it is, wherever the sheet has it. */
function isOwner(c: Component): c is OwnerRow {
  return (c as Partial<OwnerRow>).type === 'row' && (c as OwnerRow).leading?.type === 'avatar';
}

function childrenOf(c: Component): Component[] {
  const { children } = c as { children?: unknown };
  return Array.isArray(children) ? (children as Component[]) : [];
}

function findOwner(nodes: readonly Component[]): OwnerRow | null {
  for (const c of nodes) {
    const found = isOwner(c) ? c : findOwner(childrenOf(c));
    if (found) return found;
  }
  return null;
}

/** Says under the owner's name how long the tile is lit. */
export function withUntil(sheet: Screen, until: Date | null): Screen {
  const owner = until && findOwner(sheet.body ?? []);
  if (!owner) return sheet;
  const day = until.toLocaleDateString('en-GB', { day: 'numeric', month: 'long', timeZone: 'UTC' });
  const change = (c: Component): Component => {
    if (c === owner) return { ...owner, subtitle: `Up until ${day}` };
    const children = childrenOf(c);
    return children.length > 0 ? ({ ...c, children: children.map(change) } as Component) : c;
  };
  return { ...sheet, body: (sheet.body ?? []).map(change) };
}

/** Everyone can pass a tile on. */
export function withShare(sheet: Screen, url: string): Screen {
  const shares = (c: Component) => (c as { action?: { type?: string } }).action?.type === 'share';
  if (!url.startsWith('https://') || (sheet.toolbar ?? []).some(shares)) return sheet;
  const share: Component = {
    type: 'icon_button',
    icon: 'share',
    label: 'Share',
    action: { type: 'share', url, text: sheet.title ?? null },
  };
  return { ...sheet, toolbar: [share, ...(sheet.toolbar ?? [])] };
}

/** Under a tile that was shared: there is room beside it. */
export function besideSheet(sheet: Screen, free: Tile): Screen {
  const owner = findOwner(sheet.body ?? [])?.title.split(/\s+/u)[0];
  return {
    ...sheet,
    body: [
      ...(sheet.body ?? []),
      { type: 'divider' },
      { type: 'text', text: 'The tile next door is free', style: 'callout' },
      {
        type: 'button',
        label: `Hang a picture beside ${owner ?? 'it'}`,
        style: 'primary',
        action: { type: 'navigate', route: tileRoute(free.x, free.y) },
      },
    ],
  };
}
