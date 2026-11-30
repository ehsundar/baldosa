/**
 * Test helpers for the BUI renderer: a recording `BuiHost`, mounting a screen, waiting for every
 * nested Lit element to settle, and DOM queries. Imported by tests only.
 */
import { LitElement } from 'lit';
import type { GridZoom, Presentation } from '../gen/bui';
import type { BuiHost, IslandRenderer, RenderContext } from './host';
import './index';
import type { BuiScreen } from './screen';
import { DEFAULT_THEME } from './theme';
import type { Action, ActionResult, Confirm, FormValue, Screen, Toast } from './types';

export interface Call {
  readonly method: string;
  readonly args: readonly unknown[];
}

export class FakeHost implements BuiHost {
  readonly calls: Call[] = [];
  /** Results by action id; `defaultResult` otherwise. */
  readonly results = new Map<string, ActionResult>();
  defaultResult: ActionResult = { status: 'ok' };
  /** When set, `postAction` waits for it before answering (to observe in-flight state). */
  gate: Promise<void> | null = null;
  postError: Error | null = null;
  confirmAnswer = true;
  readonly screens = new Map<string, Screen>();

  private record(method: string, ...args: unknown[]): void {
    this.calls.push({ method, args });
  }

  called(method: string): Call[] {
    return this.calls.filter((c) => c.method === method);
  }

  navigate(route: string, presentation: Presentation | null): Promise<void> {
    this.record('navigate', route, presentation);
    return Promise.resolve();
  }
  dismiss(): void {
    this.record('dismiss');
  }
  replace(from: Screen, to: Screen): void {
    this.record('replace', from, to);
  }
  fetchScreen(route: string): Promise<Screen> {
    this.record('fetchScreen', route);
    const s = this.screens.get(route);
    return s ? Promise.resolve(s) : Promise.reject(new Error(`no screen ${route}`));
  }
  async postAction(
    actionId: string,
    body: Record<string, FormValue>,
    idempotencyKey: string,
    fromRoute: string,
  ): Promise<ActionResult> {
    this.record('postAction', actionId, body, idempotencyKey, fromRoute);
    if (this.gate) await this.gate;
    if (this.postError) throw this.postError;
    return this.results.get(actionId) ?? this.defaultResult;
  }
  openUrl(url: string): void {
    this.record('openUrl', url);
  }
  share(url: string, text: string | null): Promise<void> {
    this.record('share', url, text);
    return Promise.resolve();
  }
  copy(text: string): Promise<boolean> {
    this.record('copy', text);
    return Promise.resolve(true);
  }
  toast(toast: Toast): void {
    this.record('toast', toast);
  }
  invalidate(keys: readonly string[]): void {
    this.record('invalidate', [...keys]);
  }
  published(versions: Readonly<Record<string, number>>): void {
    this.record('published', versions);
  }
  gridFocus(x: number, y: number, zoom: GridZoom | null): void {
    this.record('gridFocus', x, y, zoom);
  }
  signIn(then: Action | null): void {
    this.record('signIn', then);
  }
  signOut(): Promise<void> {
    this.record('signOut');
    return Promise.resolve();
  }
  confirm(confirm: Confirm): Promise<boolean> {
    this.record('confirm', confirm);
    return Promise.resolve(this.confirmAnswer);
  }
}

/** Every element under `root`, through shadow roots. */
export function deepElements(root: ParentNode): Element[] {
  const out: Element[] = [];
  for (const el of root.querySelectorAll('*')) {
    out.push(el);
    if (el.shadowRoot) out.push(...deepElements(el.shadowRoot));
  }
  return out;
}

/** Waits until no Lit element under `root` has a pending update. */
export async function settle(root: ParentNode): Promise<void> {
  for (let i = 0; i < 20; i += 1) {
    await new Promise((r) => setTimeout(r, 0));
    const pending = deepElements(root).filter(
      (e): e is LitElement => e instanceof LitElement && e.isUpdatePending,
    );
    if (pending.length === 0) return;
    await Promise.all(pending.map((e) => e.updateComplete));
  }
}

export interface Mounted {
  readonly el: BuiScreen;
  readonly root: ShadowRoot;
  readonly host: FakeHost;
  readonly ctx: RenderContext;
}

export async function mountScreen(
  screen: Screen,
  opts: { host?: FakeHost; islands?: ReadonlyMap<string, IslandRenderer> } = {},
): Promise<Mounted> {
  const host = opts.host ?? new FakeHost();
  const ctx: RenderContext = {
    host,
    theme: DEFAULT_THEME,
    islands: opts.islands ?? new Map(),
  };
  const el = document.createElement('bui-screen');
  el.screen = screen;
  el.ctx = ctx;
  el.chrome = { back: false, close: true };
  document.body.append(el);
  await settle(document.body);
  const root = el.shadowRoot;
  if (!root) throw new Error('bui-screen has no shadow root');
  return { el, root, host, ctx };
}

/** Normalised visible-ish text of a subtree (excluding `.sr-only`). */
export function textOf(root: ParentNode): string {
  const parts: string[] = [];
  const walk = (n: Node): void => {
    if (n instanceof Element && n.classList.contains('sr-only')) return;
    if (n.nodeType === Node.TEXT_NODE) parts.push(n.textContent ?? '');
    for (const c of n.childNodes) walk(c);
  };
  walk(root);
  return parts.join(' ').replace(/\s+/gu, ' ').trim();
}

/** The `<button>` / `<a>` whose text or accessible name contains `label`. */
export function control(root: ParentNode, label: string): HTMLElement {
  const all = [...root.querySelectorAll<HTMLElement>('button, a, [role="button"]')];
  const found = all.find(
    (b) => (b.getAttribute('aria-label') ?? '').includes(label) || textOf(b).includes(label),
  );
  if (!found) throw new Error(`No control labelled ${label}`);
  return found;
}

export async function click(root: ParentNode, label: string): Promise<void> {
  control(root, label).click();
  await settle(document.body);
}

declare global {
  interface HTMLElementTagNameMap {
    'bui-screen': BuiScreen;
  }
}
