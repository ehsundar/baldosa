/**
 * HTTP access for BUI and auth (docs/06-api.md, docs/07-auth.md, docs/12-server-driven-ui.md §9).
 *
 * - Every API request sends `Baldosa-Client: web/<version>` and `credentials: 'include'` (the
 *   `HttpOnly` session cookie); UI requests also send `Baldosa-UI` and `Baldosa-Islands`.
 * - Every state-changing request sends `X-Baldosa-Client: web` and a JSON body (CSRF, docs/07 §2).
 * - `call` / `submit` carry an `Idempotency-Key`.
 * - Public documents (the pre-built tile sheet) come from the CDN with a plain `GET`: no cookies and
 *   no custom headers, so the bucket needs no CORS preflight.
 */
import {
  BUI_VERSION,
  isActionResult,
  isScreen,
  isTheme,
  type ActionResult,
  type Screen,
  type Theme,
} from './types';

/** `Baldosa-Client` value for this build. */
export const CLIENT_ID = `web/${__BALDOSA_VERSION__}`;

export class HttpError extends Error {
  constructor(
    readonly status: number,
    readonly code: string | null,
    message: string,
    /** The data API's human-readable `error.message`, when the server sent one. */
    readonly serverMessage: string | null = null,
  ) {
    super(message);
    this.name = 'HttpError';
  }
}

/** The response was not a document of the expected kind. */
export class DocumentError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DocumentError';
  }
}

export interface SessionUser {
  readonly id: string;
  readonly email: string;
  readonly display_name: string;
  readonly avatar_url: string | null;
  readonly role: string;
}

export interface ApiClientOptions {
  readonly apiBaseUrl: string;
  readonly fetchFn: typeof fetch;
  /** Islands this client implements, sent as `Baldosa-Islands`. */
  readonly islands: readonly string[];
}

export type ScreenResponse =
  | { readonly kind: 'screen'; readonly screen: Screen; readonly etag: string | null }
  | { readonly kind: 'not_modified' };

async function errorBody(res: Response): Promise<{ code: string | null; message: string | null }> {
  try {
    const body: unknown = await res.json();
    const err = (body as { error?: { code?: unknown; message?: unknown } } | null)?.error;
    return {
      code: typeof err?.code === 'string' ? err.code : null,
      message: typeof err?.message === 'string' && err.message !== '' ? err.message : null,
    };
  } catch {
    return { code: null, message: null };
  }
}

async function errorCode(res: Response): Promise<string | null> {
  return (await errorBody(res)).code;
}

/** A random UUID (v4) for idempotency keys. */
export function randomId(): string {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = ((b[6] ?? 0) & 0x0f) | 0x40;
  b[8] = ((b[8] ?? 0) & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, '0')).join('');
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

/** Whitespace, control characters and `\` — refused anywhere in a route (browsers treat `/\host` like `//host`). */
const ROUTE_FORBIDDEN = /[\p{White_Space}\p{Cc}\\]/u;

/**
 * A route is a path (`/wallet`, `/listing/edit?rental=…`): one leading `/` (not `//`), and no
 * whitespace, control characters or `\` — the same rule as the server's `check_route`. Anything else
 * is refused.
 */
export function isRoute(route: unknown): route is string {
  return (
    typeof route === 'string' &&
    route.startsWith('/') &&
    !route.startsWith('//') &&
    !ROUTE_FORBIDDEN.test(route)
  );
}

/** A single-use sign-in nonce from `POST /v1/auth/nonce` (docs/07-auth.md §2). */
export interface SignInNonce {
  readonly nonce: string;
  readonly expires_at: string;
}

export class ApiClient {
  constructor(private readonly opts: ApiClientOptions) {}

  get apiBaseUrl(): string {
    return this.opts.apiBaseUrl;
  }

  private headers(ui: boolean, write: boolean): Record<string, string> {
    const h: Record<string, string> = { Accept: 'application/json', 'Baldosa-Client': CLIENT_ID };
    if (ui) {
      h['Baldosa-UI'] = BUI_VERSION;
      h['Baldosa-Islands'] = this.opts.islands.join(',');
    }
    if (write) {
      h['Content-Type'] = 'application/json';
      h['X-Baldosa-Client'] = 'web';
    }
    return h;
  }

  private async request(
    path: string,
    init: { method?: string; ui?: boolean; body?: unknown; headers?: Record<string, string> },
  ): Promise<Response> {
    const write = (init.method ?? 'GET') !== 'GET';
    const res = await this.opts.fetchFn(`${this.opts.apiBaseUrl}${path}`, {
      method: init.method ?? 'GET',
      credentials: 'include',
      headers: { ...this.headers(init.ui ?? false, write), ...init.headers },
      ...(write ? { body: JSON.stringify(init.body ?? {}) } : {}),
    });
    return res;
  }

  /** `GET /v1/ui/screens{route}`, revalidating with `If-None-Match` when an `etag` is given. */
  async screen(route: string, etag?: string | null): Promise<ScreenResponse> {
    if (!isRoute(route)) throw new DocumentError(`Not a route: ${String(route)}`);
    const res = await this.request(`/v1/ui/screens${route}`, {
      ui: true,
      headers: etag ? { 'If-None-Match': etag } : {},
    });
    if (res.status === 304) return { kind: 'not_modified' };
    if (!res.ok)
      throw new HttpError(res.status, await errorCode(res), `GET ${route}: ${res.status}`);
    const doc: unknown = await res.json();
    if (!isScreen(doc)) throw new DocumentError(`GET ${route} did not return a screen.`);
    return { kind: 'screen', screen: doc, etag: res.headers.get('ETag') };
  }

  /** `POST /v1/ui/actions/{action_id}`; transport failures (401, 403, 429, 5xx) throw `HttpError`. */
  async action(
    actionId: string,
    body: Record<string, unknown>,
    idempotencyKey: string,
  ): Promise<ActionResult> {
    const res = await this.request(`/v1/ui/actions/${encodeURIComponent(actionId)}`, {
      method: 'POST',
      ui: true,
      body,
      headers: { 'Idempotency-Key': idempotencyKey },
    });
    if (!res.ok) {
      throw new HttpError(res.status, await errorCode(res), `POST ${actionId}: ${res.status}`);
    }
    const doc: unknown = await res.json();
    if (!isActionResult(doc))
      throw new DocumentError(`${actionId} did not return an ActionResult.`);
    return doc;
  }

  /**
   * A data-API call (docs/06-api.md §2): JSON in, JSON out. Errors use the one error shape and throw
   * `HttpError` carrying its `code` and `message`.
   */
  async data(method: 'GET' | 'POST', path: string, body?: unknown): Promise<unknown> {
    const res = await this.request(path, { method, ...(method === 'POST' ? { body } : {}) });
    if (!res.ok) {
      const err = await errorBody(res);
      throw new HttpError(res.status, err.code, `${method} ${path}: ${res.status}`, err.message);
    }
    if (res.status === 204) return null;
    return res.json();
  }

  async theme(): Promise<Theme> {
    const res = await this.request('/v1/ui/theme', { ui: true });
    if (!res.ok) throw new HttpError(res.status, await errorCode(res), `GET theme: ${res.status}`);
    const doc: unknown = await res.json();
    if (!isTheme(doc)) throw new DocumentError('GET /v1/ui/theme did not return a theme.');
    return doc;
  }

  /** The signed-in user, or `null` when signed out (401). */
  async session(): Promise<SessionUser | null> {
    const res = await this.request('/v1/auth/session', {});
    if (res.status === 401) return null;
    if (!res.ok)
      throw new HttpError(res.status, await errorCode(res), `GET session: ${res.status}`);
    return parseUser(await res.json());
  }

  /** `POST /v1/auth/nonce`: a fresh single-use nonce to pass to Google Identity Services. */
  async signInNonce(): Promise<SignInNonce> {
    const res = await this.request('/v1/auth/nonce', { method: 'POST', body: {} });
    if (!res.ok) throw new HttpError(res.status, await errorCode(res), `POST nonce: ${res.status}`);
    const body = (await res.json()) as Partial<SignInNonce> | null;
    if (typeof body?.nonce !== 'string' || body.nonce === '' || typeof body.expires_at !== 'string')
      throw new DocumentError('POST /v1/auth/nonce did not return a nonce.');
    return { nonce: body.nonce, expires_at: body.expires_at };
  }

  async signInWithGoogle(idToken: string, nonce: string): Promise<SessionUser> {
    return this.signIn('/v1/auth/google', { id_token: idToken, nonce, client: 'web' });
  }

  /** Local development only (`features.dev_auth`). */
  async signInDev(email: string, displayName: string): Promise<SessionUser> {
    const body: Record<string, string> = { email, client: 'web' };
    if (displayName !== '') body.display_name = displayName;
    return this.signIn('/v1/auth/dev', body);
  }

  async signOut(): Promise<void> {
    const res = await this.request('/v1/auth/logout', { method: 'POST', body: {} });
    if (!res.ok && res.status !== 401) {
      throw new HttpError(res.status, await errorCode(res), `POST logout: ${res.status}`);
    }
  }

  private async signIn(path: string, body: Record<string, string>): Promise<SessionUser> {
    const res = await this.request(path, { method: 'POST', body });
    if (!res.ok)
      throw new HttpError(res.status, await errorCode(res), `POST ${path}: ${res.status}`);
    return parseUser(await res.json());
  }
}

function parseUser(json: unknown): SessionUser {
  const u = (json as { user?: Partial<SessionUser> } | null)?.user;
  if (!u || typeof u.id !== 'string' || typeof u.display_name !== 'string') {
    throw new DocumentError('The session response has no user.');
  }
  return {
    id: u.id,
    email: typeof u.email === 'string' ? u.email : '',
    display_name: u.display_name,
    avatar_url: typeof u.avatar_url === 'string' ? u.avatar_url : null,
    role: typeof u.role === 'string' ? u.role : 'member',
  };
}

/** Plain `GET` of a public bucket document (no credentials, no custom headers). */
export async function fetchPublicScreen(fetchFn: typeof fetch, url: string): Promise<Screen> {
  const res = await fetchFn(url, { credentials: 'omit' });
  if (!res.ok) throw new HttpError(res.status, null, `GET ${url}: ${res.status}`);
  const doc: unknown = await res.json();
  if (!isScreen(doc)) throw new DocumentError(`${url} is not a screen.`);
  return doc;
}
