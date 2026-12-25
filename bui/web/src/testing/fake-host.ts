/** A `BuiHost` that records what it is asked to do, for tests and the gallery. */
import type { BuiHost } from '../render/host';
import type { Action, ActionResult, Confirm, FormValue, Screen, Toast } from '../protocol/types';

export interface FakeHost extends BuiHost {
  readonly calls: { readonly method: string; readonly args: readonly unknown[] }[];
  /** What `postAction` answers next (default: `{status: "ok"}`). */
  nextResult: ActionResult | Error;
  /** What `confirm` answers (default `true`). */
  confirmAnswer: boolean;
  /** Screens `fetchScreen` / `navigate` know, by route. */
  readonly screens: Map<string, Screen>;
  readonly toasts: Toast[];
}

export function fakeHost(overrides: Partial<BuiHost> = {}): FakeHost {
  const calls: FakeHost['calls'] = [];
  const record = (method: string, ...args: unknown[]) => calls.push({ method, args });
  const host: FakeHost = {
    calls,
    nextResult: { status: 'ok' },
    confirmAnswer: true,
    screens: new Map(),
    toasts: [],
    navigate(route, presentation) {
      record('navigate', route, presentation);
      return Promise.resolve();
    },
    dismiss() {
      record('dismiss');
    },
    fetchScreen(route) {
      record('fetchScreen', route);
      const s = host.screens.get(route);
      return s ? Promise.resolve(s) : Promise.reject(new Error(`no screen ${route}`));
    },
    fetchFile(path) {
      record('fetchFile', path);
      return Promise.resolve(new Blob(['RIFF'], { type: 'audio/wav' }));
    },
    uploadPicture(endpoint, file) {
      record('uploadPicture', endpoint, file.name);
      return Promise.resolve(`https://cdn.baldosa.test/${file.name}`);
    },
    postAction(actionId: string, body: Record<string, FormValue>, key: string, fromRoute: string) {
      record('postAction', actionId, body, key, fromRoute);
      const r = host.nextResult;
      return r instanceof Error ? Promise.reject(r) : Promise.resolve(r);
    },
    replace(current, next) {
      record('replace', current, next);
    },
    invalidate(keys) {
      record('invalidate', [...keys]);
    },
    toast(t) {
      record('toast', t);
      host.toasts.push(t);
    },
    confirm(c: Confirm) {
      record('confirm', c);
      return Promise.resolve(host.confirmAnswer);
    },
    openUrl(url) {
      record('openUrl', url);
    },
    share(url, text) {
      record('share', url, text);
      return Promise.resolve();
    },
    copy(text) {
      record('copy', text);
      return Promise.resolve(true);
    },
    signIn(then: Action | null) {
      record('signIn', then);
    },
    signOut() {
      record('signOut');
      return Promise.resolve();
    },
    appAction(action) {
      record('appAction', action);
      return false;
    },
    published(v) {
      record('published', v);
    },
    ...overrides,
  };
  return host;
}

/** The calls made to `method`, by argument list. */
export function callsTo(host: FakeHost, method: string): (readonly unknown[])[] {
  return host.calls.filter((c) => c.method === method).map((c) => c.args);
}
