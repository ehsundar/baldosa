/**
 * Executes BUI actions and applies `ActionResult`s (bui/docs/server-driven-ui.md §4.3, §4.4, §9).
 * Actions are data; this is the only place that turns them into behaviour.
 */
import { HttpError, isRoute, randomId } from '../protocol/api';
import { allowedUrl } from '../protocol/media';
import {
  ACTION_TYPES,
  GENERIC_ERROR,
  PRESENTATIONS,
  RESULT_STATUSES,
  UPDATE_TO_USE,
  enumOr,
  isObject,
  type Action,
  type ActionResult,
  type Banner,
  type Confirm,
  type FormValue,
  type Toast,
} from '../protocol/types';
import type { BuiHost, FormScope, ScreenScope } from './host';

export interface ActionContext {
  readonly host: BuiHost;
  /** The screen the action came from (absent for actions run by the shell itself). */
  readonly scope: ScreenScope | null;
  /** The enclosing form of the element that triggered the action, if any. */
  readonly form: FormScope | null;
  /** The element (or other stable object) that triggered the action, for idempotency keys. */
  readonly source: object;
}

const NETWORK_ERROR = 'Check your connection and try again.';
const RATE_LIMITED = 'Too many requests. Please wait a moment and try again.';
const FORBIDDEN = 'You do not have permission to do that.';
const NOT_SAVED = 'Your last changes are not saved yet. Please try again in a moment.';
const LEAVE: Confirm = {
  title: 'Leave without saving?',
  message: 'Your last changes are not saved.',
  confirm_label: 'Leave',
  cancel_label: 'Stay',
  destructive: true,
};
const COPY_FAILED = 'Copying is not available in this browser.';

/**
 * Idempotency key per user intent: one key per triggering element, kept until the server answers with
 * an `ActionResult`, so a retry after a lost response reuses it and is never applied twice.
 */
const pendingKeys = new WeakMap<object, string>();

function intentKey(source: object): string {
  let key = pendingKeys.get(source);
  if (key === undefined) {
    key = randomId();
    pendingKeys.set(source, key);
  }
  return key;
}

function formValues(v: unknown): Record<string, FormValue> {
  const out: Record<string, FormValue> = {};
  if (!isObject(v)) return out;
  for (const [k, value] of Object.entries(v)) {
    if (
      typeof value === 'string' ||
      typeof value === 'boolean' ||
      (typeof value === 'number' && Number.isInteger(value)) ||
      (Array.isArray(value) && value.every((x) => typeof x === 'string'))
    ) {
      out[k] = value;
    }
  }
  return out;
}

/**
 * Lets the screen's forms finish first (an editor that saves while people write), so that what runs next
 * finds everything saved. `false` when something could not be saved.
 */
async function settle(ctx: ActionContext): Promise<boolean> {
  const forms = ctx.scope?.unsettledForms() ?? [];
  if (forms.length === 0) return true;
  const all = await Promise.all(forms.map((f) => f.settle()));
  return all.every(Boolean);
}

const danger = (text: string): Banner => ({ tone: 'danger', text });

/** Runs one action. Never throws: failures surface as banners or toasts. */
export async function runAction(action: unknown, ctx: ActionContext): Promise<void> {
  if (!isObject(action) || typeof action.type !== 'string') return;
  const { host } = ctx;
  if (!ACTION_TYPES.has(action.type)) {
    // §9: unknown action → its fallback action, else the notice.
    if (isObject(action.fallback)) await runAction(action.fallback, ctx);
    else host.toast({ text: UPDATE_TO_USE, tone: 'info' });
    return;
  }
  const a = action as unknown as Action;
  switch (a.type) {
    case 'navigate':
      if (isRoute(a.route)) {
        if (!(await settle(ctx)) && !(await host.confirm(LEAVE))) return;
        const p = a.presentation == null ? null : enumOr(a.presentation, PRESENTATIONS, 'push');
        await host.navigate(a.route, p);
      }
      return;
    case 'dismiss':
      host.dismiss();
      return;
    case 'submit':
      await submit(a.action_id, a.form ?? null, formValues(a.extra), ctx);
      return;
    case 'call':
      await settle(ctx);
      await post(a.action_id, formValues(a.params), null, ctx);
      return;
    case 'open_url':
      await openUrl(a.url, a.trusted === true, host);
      return;
    case 'share': {
      const u = allowedUrl(a.url);
      if (u?.protocol === 'https:') await host.share(u.href, a.text ?? null);
      return;
    }
    case 'copy':
      if (await host.copy(a.text)) host.toast({ text: a.toast, tone: 'neutral' });
      else host.toast({ text: COPY_FAILED, tone: 'warning' });
      return;
    case 'refresh':
      host.invalidate(a.keys.filter((k) => typeof k === 'string'));
      return;
    case 'sign_in':
      host.signIn(a.then ?? null);
      return;
    case 'sign_out':
      await host.signOut();
      return;
    case 'print':
      // The screen's `document` (if any) decides what prints; see render/document.ts.
      if (typeof window !== 'undefined' && typeof window.print === 'function') window.print();
      return;
    default:
      // App-specific actions (`grid_focus`): the app's handler, else the notice.
      if (!host.appAction(a)) host.toast({ text: UPDATE_TO_USE, tone: 'info' });
  }
}

async function openUrl(url: string, trusted: boolean, host: BuiHost): Promise<void> {
  const u = allowedUrl(url);
  if (!u) return;
  // Links out of our domains show their destination first (§10); mail and phone links go straight to
  // the system, which asks on its own.
  if (u.protocol === 'https:' && !trusted) {
    const ok = await host.confirm({
      title: 'Open this link?',
      message: u.href,
      confirm_label: 'Open',
      cancel_label: 'Cancel',
    });
    if (!ok) return;
  }
  host.openUrl(u.href);
}

async function submit(
  actionId: string,
  formId: string | null,
  extra: Record<string, FormValue>,
  ctx: ActionContext,
): Promise<void> {
  const form = formId === null ? ctx.form : (ctx.scope?.findForm(formId) ?? null);
  if (form) {
    form.clearErrors();
    form.showBanner(null);
    if (!form.validate()) return;
    if (form.unsettled) {
      form.setBusy(true);
      const saved = await form.settle().finally(() => {
        form.setBusy(false);
      });
      if (!saved) {
        form.showBanner(danger(NOT_SAVED));
        return;
      }
    }
  }
  const body = { ...(form?.values() ?? {}), ...extra };
  form?.setBusy(true);
  let status: string | null;
  // `values` in the answer: the form goes on with them instead of starting again.
  let kept = false;
  const keep = (values: Record<string, FormValue>) => {
    kept = true;
    form?.setValues(values);
  };
  try {
    status = await post(actionId, body, form, ctx, keep);
  } finally {
    form?.setBusy(false);
  }
  // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- `keep` sets it
  if (status === 'ok' && !kept) form?.reset();
}

async function post(
  actionId: string,
  body: Record<string, FormValue>,
  form: FormScope | null,
  ctx: ActionContext,
  keep?: (values: Record<string, FormValue>) => void,
): Promise<string | null> {
  const key = intentKey(ctx.source);
  let result: ActionResult;
  try {
    result = await ctx.host.postAction(actionId, body, key, ctx.scope?.screen.route ?? '/');
  } catch (err) {
    // No ActionResult: keep the key so a retry of the same intent is deduplicated by the server.
    if (err instanceof HttpError) {
      if (err.status === 401) {
        pendingKeys.delete(ctx.source);
        if (ctx.host.sessionEnded) ctx.host.sessionEnded();
        else ctx.host.signIn(null);
        return null;
      }
      const text =
        err.status === 429 ? RATE_LIMITED : err.status === 403 ? FORBIDDEN : GENERIC_ERROR;
      showBanner(danger(text), form, ctx);
    } else {
      showBanner(danger(NETWORK_ERROR), form, ctx);
    }
    return null;
  }
  pendingKeys.delete(ctx.source);
  if (result.status === 'ok' && isObject(result.values)) keep?.(formValues(result.values));
  await applyResult(result, { ...ctx, form: form ?? ctx.form });
  return result.status;
}

function showBanner(b: Banner | null, form: FormScope | null, ctx: ActionContext): void {
  if (form) form.showBanner(b);
  else if (ctx.scope) ctx.scope.showBanner(b);
  else if (b) ctx.host.toast({ text: b.text, tone: b.tone });
}

function toastOf(v: unknown): Toast | null {
  return isObject(v) && typeof v.text === 'string' ? (v as unknown as Toast) : null;
}

function bannerOf(v: unknown): Banner | null {
  return isObject(v) && typeof v.text === 'string' ? (v as unknown as Banner) : null;
}

function keysOf(v: unknown): string[] {
  return Array.isArray(v) ? v.filter((k): k is string => typeof k === 'string') : [];
}

/** Applies an `ActionResult` (§4.4); an unknown `status` is treated as `error` and runs nothing else. */
export async function applyResult(result: ActionResult, ctx: ActionContext): Promise<void> {
  const { host } = ctx;
  const r = result as unknown as Record<string, unknown>;
  if (!RESULT_STATUSES.has(result.status)) {
    showBanner(bannerOf(r.banner) ?? danger(GENERIC_ERROR), ctx.form, ctx);
    return;
  }
  switch (result.status) {
    case 'ok': {
      const toast = toastOf(result.toast);
      if (toast) host.toast(toast);
      if (isObject(result.published) && host.published) {
        const published: Record<string, number> = {};
        for (const [k, v] of Object.entries(result.published)) {
          if (typeof v === 'number' && Number.isInteger(v)) published[k] = v;
        }
        host.published(published);
      }
      const keys = keysOf(result.invalidate);
      if (keys.length > 0) host.invalidate(keys);
      if (result.then) await runAction(result.then, ctx);
      return;
    }
    case 'invalid': {
      const errors: Record<string, string> = {};
      for (const [k, v] of Object.entries(
        isObject(result.field_errors) ? result.field_errors : {},
      )) {
        if (typeof v === 'string') errors[k] = v;
      }
      const unmatched = ctx.form ? ctx.form.showFieldErrors(errors) : Object.values(errors);
      const b = bannerOf(result.banner);
      if (unmatched.length > 0) {
        const extra = unmatched.join(' ');
        showBanner(b ? { ...b, text: `${b.text} ${extra}` } : danger(extra), ctx.form, ctx);
      } else if (b) {
        showBanner(b, ctx.form, ctx);
      }
      return;
    }
    case 'error': {
      showBanner(bannerOf(result.banner) ?? danger(GENERIC_ERROR), ctx.form, ctx);
      const keys = keysOf(result.invalidate);
      if (keys.length > 0) host.invalidate(keys);
      if (result.then) await runAction(result.then, ctx);
      return;
    }
    case 'replace': {
      if (ctx.scope) host.replace(ctx.scope.screen, result.screen);
      const toast = toastOf(result.toast);
      if (toast) host.toast(toast);
      const keys = keysOf(result.invalidate);
      if (keys.length > 0) host.invalidate(keys);
      return;
    }
  }
}
