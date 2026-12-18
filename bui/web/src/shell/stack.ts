/**
 * The screen stack (bui/docs/server-driven-ui.md §4.1, §6), as pure functions so they can be tested.
 *
 * Entries live in *layers*: layer 0 is the page; every `sheet` or `full_screen` opens a new layer on
 * top; `push` adds to the top layer (so a push from inside a sheet stays in the sheet, with Back);
 * `replace` swaps the top entry; `root` starts again from one entry. Each layer shows its last entry.
 */
import type { Screen } from '../protocol/types';

export type LayerKind = 'page' | 'sheet' | 'full_screen';
export type EntryStatus = 'loading' | 'ready' | 'error' | 'not_found' | 'sign_in';

export interface Entry {
  readonly key: number;
  readonly route: string;
  readonly layer: number;
  readonly kind: LayerKind;
  readonly screen: Screen | null;
  readonly etag: string | null;
  readonly status: EntryStatus;
}

export type Placement = 'push' | 'sheet' | 'full_screen' | 'replace' | 'root';

let nextKey = 1;

export function entry(
  route: string,
  layer: number,
  kind: LayerKind,
  screen: Screen | null = null,
): Entry {
  return {
    key: nextKey++,
    route,
    layer,
    kind,
    screen,
    etag: null,
    status: screen ? 'ready' : 'loading',
  };
}

/** Adds `screen` (fetched for `route`) to the stack as `placement` says. */
export function place(
  stack: readonly Entry[],
  route: string,
  screen: Screen,
  etag: string | null,
  placement: Placement,
): Entry[] {
  const top = stack.at(-1);
  const make = (layer: number, kind: LayerKind): Entry => ({
    ...entry(route, layer, kind, screen),
    etag,
  });
  if (!top || placement === 'root') return [make(0, 'page')];
  switch (placement) {
    case 'replace':
      return [...stack.slice(0, -1), make(top.layer, top.kind)];
    case 'push':
      return [...stack, make(top.layer, top.kind)];
    case 'sheet':
    case 'full_screen':
      return [...stack, make(top.layer + 1, placement)];
  }
}

/** The entry each layer shows (its last), bottom first. */
export function visible(stack: readonly Entry[]): Entry[] {
  const out: Entry[] = [];
  for (const e of stack) {
    if (out.at(-1)?.layer === e.layer) out[out.length - 1] = e;
    else out.push(e);
  }
  return out;
}

/** Whether `e` has an entry below it in its own layer (it shows Back). */
export function canGoBack(stack: readonly Entry[], e: Entry): boolean {
  const i = stack.indexOf(e);
  return i > 0 && stack[i - 1]?.layer === e.layer;
}

/** Entries whose screen depends on one of `keys` (exact match, §8). */
export function dependents(stack: readonly Entry[], keys: ReadonlySet<string>): Entry[] {
  return stack.filter((e) => e.screen?.refresh?.keys?.some((k) => keys.has(k)) ?? false);
}

/** Replaces the entry with `key` by `f(entry)`. */
export function update(stack: readonly Entry[], key: number, f: (e: Entry) => Entry): Entry[] {
  return stack.map((e) => (e.key === key ? f(e) : e));
}
