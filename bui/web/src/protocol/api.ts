/**
 * HTTP access for BUI (bui/docs/server-driven-ui.md §3, §4.3, §9), the same for every app:
 *
 * - `GET {api}/v1/ui/screens{route}` (with `If-None-Match`), `POST {api}/v1/ui/actions/{id}`,
 *   `GET {api}/v1/ui/theme`.
 * - Every request sends `Baldosa-Client: web/<version>`, `Baldosa-UI`, `Baldosa-Islands` and `Baldosa-Day`, and
 *   the access token when signed in (`webFetch`; the gateway turns it into identity headers,
 *   identity/docs/identity.md §5).
 * - Every write sends a JSON body and, for `call` and `submit`, an `Idempotency-Key`.
 */
import {
  BUI_VERSION,
  isActionResult,
  isScreen,
  isTheme,
  type ActionResult,
  type FormValue,
  type Screen,
  type Theme,
} from './types';
import { webFetch } from './session';
import { uploadPicture } from './upload';

export class HttpError extends Error {
  constructor(
    readonly status: number,
    readonly code: string | null,
    message: string,
  ) {
    super(message);
    this.name = 'HttpError';
  }
}

/** The calendar day where the person is, `2026-12-24`: only the browser knows what "today" is. */
function localDay(now = new Date()): string {
  const two = (n: number) => String(n).padStart(2, '0');
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}

/** The response was not a document of the expected kind. */
export class DocumentError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DocumentError';
  }
}

export interface ApiClientOptions {
  /** The app's API on the same origin, e.g. `/todos/api`. */
  readonly apiBaseUrl: string;
  /** `Baldosa-Client` value, e.g. `web/1.0.0`. */
  readonly clientId: string;
  /** Islands this client implements, sent as `Baldosa-Islands`. */
  readonly islands: readonly string[];
  readonly fetchFn?: typeof fetch;
}

export type ScreenResponse =
  | { readonly kind: 'screen'; readonly screen: Screen; readonly etag: string | null }
  | { readonly kind: 'not_modified' };

async function errorCode(res: Response): Promise<string | null> {
  try {
    const body: unknown = await res.json();
    const code = (body as { error?: { code?: unknown } } | null)?.error?.code;
    return typeof code === 'string' ? code : null;
  } catch {
    return null;
  }
}

/** A random UUID (v4) for idempotency keys. */
export function randomId(): string {
  return crypto.randomUUID();
}

/** Whitespace, control characters and `\` — refused anywhere in a route (`/\host` acts like `//host`). */
const ROUTE_FORBIDDEN = /[\p{White_Space}\p{Cc}\\]/u;

/**
 * A route is a path (`/wallet`, `/listing/edit?rental=…`): one leading `/` (not `//`), and no
 * whitespace, control characters or `\` — the same rule as the server's `check_route`.
 */
export function isRoute(route: unknown): route is string {
  return (
    typeof route === 'string' &&
    route.startsWith('/') &&
    !route.startsWith('//') &&
    !ROUTE_FORBIDDEN.test(route)
  );
}

export class ApiClient {
  private readonly fetchFn: typeof fetch;

  constructor(private readonly opts: ApiClientOptions) {
    this.fetchFn = opts.fetchFn ?? webFetch;
  }

  private request(
    path: string,
    init: { method?: 'GET' | 'POST'; body?: unknown; headers?: Record<string, string> } = {},
  ): Promise<Response> {
    const write = init.method === 'POST';
    return this.fetchFn(`${this.opts.apiBaseUrl}${path}`, {
      method: init.method ?? 'GET',
      headers: {
        Accept: 'application/json',
        'Baldosa-Client': this.opts.clientId,
        'Baldosa-Day': localDay(),
        'Baldosa-UI': BUI_VERSION,
        'Baldosa-Islands': this.opts.islands.join(','),
        ...(write ? { 'Content-Type': 'application/json' } : {}),
        ...init.headers,
      },
      ...(write ? { body: JSON.stringify(init.body ?? {}) } : {}),
    });
  }

  /** `GET /v1/ui/screens{route}`, revalidating with `If-None-Match` when an `etag` is given. */
  async screen(route: string, etag?: string | null): Promise<ScreenResponse> {
    if (!isRoute(route)) throw new DocumentError(`Not a route: ${String(route)}`);
    const res = await this.request(`/v1/ui/screens${route}`, {
      headers: etag ? { 'If-None-Match': etag } : {},
    });
    if (res.status === 304) return { kind: 'not_modified' };
    if (!res.ok) {
      throw new HttpError(res.status, await errorCode(res), `GET ${route}: ${res.status}`);
    }
    const doc: unknown = await res.json();
    if (!isScreen(doc)) throw new DocumentError(`GET ${route} did not return a screen.`);
    return { kind: 'screen', screen: doc, etag: res.headers.get('ETag') };
  }

  /** `POST /v1/ui/actions/{id}`; transport failures (401, 403, 429, 5xx) throw `HttpError`. */
  async action(
    actionId: string,
    body: Record<string, FormValue>,
    idempotencyKey: string,
  ): Promise<ActionResult> {
    const res = await this.request(`/v1/ui/actions/${encodeURIComponent(actionId)}`, {
      method: 'POST',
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

  /** `GET {api}{path}`: a private file, such as a recording. */
  async file(path: string): Promise<Blob> {
    if (!path.startsWith('/v1/') || path.includes('..'))
      throw new DocumentError(`Not a file of the app: ${path}`);
    const res = await this.request(path);
    if (!res.ok)
      throw new HttpError(res.status, await errorCode(res), `GET ${path}: ${res.status}`);
    return res.blob();
  }

  /** Uploads a picture through the app's media API at `endpoint`; answers with its address. */
  uploadPicture(endpoint: string, file: File): Promise<string> {
    return uploadPicture((path, init) => this.request(path, init), endpoint, file);
  }

  /** `GET /v1/ui/theme`. */
  async theme(): Promise<Theme> {
    const res = await this.request('/v1/ui/theme');
    if (!res.ok) throw new HttpError(res.status, await errorCode(res), `GET theme: ${res.status}`);
    const doc: unknown = await res.json();
    if (!isTheme(doc)) throw new DocumentError('GET /v1/ui/theme did not return a theme.');
    return doc;
  }
}
