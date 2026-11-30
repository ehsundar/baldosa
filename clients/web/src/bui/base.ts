/**
 * Base class of every BUI element. Elements render into their own light DOM so that inputs are real
 * descendants of the `<form>` of `<bui-form>` and ARIA relations (labels, descriptions) work; all
 * styling lives in `<bui-screen>`'s shadow root (`styles.ts`).
 */
import { LitElement } from 'lit';
import type { RenderContext } from './host';
import type { Confirm } from './types';

// eslint-disable-next-line @typescript-eslint/no-unnecessary-type-parameters -- subclasses narrow `node`
export abstract class BuiElement<T> extends LitElement {
  static override properties = {
    node: { attribute: false },
    ctx: { attribute: false },
  };

  declare node: T;
  declare ctx: RenderContext;

  protected override createRenderRoot(): HTMLElement {
    return this;
  }
}

export interface BuiActionDetail {
  readonly action: unknown;
  readonly confirm: Confirm | null;
  readonly source: HTMLElement;
  /** Set synchronously by the listener: settles when the action has finished. */
  promise: Promise<void> | null;
}

export const BUI_ACTION_EVENT = 'bui-action';

/**
 * Asks the enclosing `<bui-screen>` to run `action` (after `confirm`, if any). Resolves when the
 * action has finished (e.g. the submit round trip), so the caller can show progress meanwhile.
 */
export function emitAction(
  source: HTMLElement,
  action: unknown,
  confirm: Confirm | null = null,
): Promise<void> {
  const detail: BuiActionDetail = { action, confirm, source, promise: null };
  source.dispatchEvent(
    new CustomEvent<BuiActionDetail>(BUI_ACTION_EVENT, { detail, bubbles: true, composed: true }),
  );
  return detail.promise ?? Promise.resolve();
}

declare global {
  interface HTMLElementEventMap {
    'bui-action': CustomEvent<BuiActionDetail>;
  }
}
