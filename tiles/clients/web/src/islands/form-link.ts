/**
 * How islands in one form follow each other before the form is saved (docs/12 §4.2 `tile_preview`
 * `live`): `image_upload` announces its tile picture and the accents of its pictures,
 * `colour_picker` its colour, and `tile_preview` / `colour_picker` listen. Plain DOM events within
 * the enclosing form (or, outside a form, the screen's shadow root) — no shared state.
 */

export const ISLAND_FIELD_EVENT = 'baldosa-island-field';

/** The tile picture as `image_upload` currently has it. */
export interface TileImage {
  readonly url: string | null;
  /** Accent of the tile picture once processed (the listing's default colour, docs/08 §4). */
  readonly accent: string | null;
}

export type IslandField =
  | {
      readonly kind: 'image_upload';
      readonly name: string;
      readonly tile: TileImage | null;
      /** Accents of all processed pictures, tile first, without duplicates. */
      readonly accents: readonly string[];
    }
  | { readonly kind: 'colour_picker'; readonly name: string; readonly colour: string | null };

/** Implemented by island elements that publish a field. */
export interface IslandFieldSource {
  islandField(): IslandField;
}

/**
 * Makes `el` (an island's root element) a source of its current field for listeners that connect
 * later (`currentIslandFields`); returns the undo.
 */
export function bindIslandField(el: HTMLElement, current: () => IslandField): () => void {
  el.setAttribute('data-island-field', '');
  Object.assign(el, { islandField: current });
  return () => {
    el.removeAttribute('data-island-field');
    Reflect.deleteProperty(el, 'islandField');
  };
}

/** Where linked islands meet: the enclosing `<form>`, else the root (screen shadow root). */
export function linkScope(el: Element): EventTarget & ParentNode {
  const form = el.closest('form');
  if (form) return form;
  const root = el.getRootNode();
  return root instanceof Document || root instanceof ShadowRoot ? root : el.ownerDocument;
}

export function emitIslandField(el: HTMLElement, field: IslandField): void {
  el.dispatchEvent(
    new CustomEvent<IslandField>(ISLAND_FIELD_EVENT, { detail: field, bubbles: true }),
  );
}

/** Current fields of the islands in `scope` (for a listener that connects after them). */
export function currentIslandFields(scope: ParentNode): IslandField[] {
  return [...scope.querySelectorAll('[data-island-field]')]
    .filter((el): el is Element & IslandFieldSource => 'islandField' in el)
    .map((el) => el.islandField());
}

/** Subscribes to fields in `scope`; returns the unsubscribe function. */
export function onIslandField(
  scope: EventTarget,
  handler: (field: IslandField) => void,
): () => void {
  const listener = (e: Event): void => {
    handler((e as CustomEvent<IslandField>).detail);
  };
  scope.addEventListener(ISLAND_FIELD_EVENT, listener);
  return () => {
    scope.removeEventListener(ISLAND_FIELD_EVENT, listener);
  };
}
