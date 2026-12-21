/**
 * The platform session in the browser (identity/docs/identity.md §4, ADR-0042). No cookies: the web is an
 * OAuth client like a native app, and its tokens live in localStorage, shared by every app on the origin
 * (sign in to one, signed in to all). Signing in itself happens on identity's pages (`/auth/login`,
 * `identity/src/web.js`), which store the session; this module uses it, refreshes it and forgets it.
 *
 * Apps make every request with `webFetch`: a `fetch` that adds the access token to requests to our own
 * origin, renews it shortly before it expires, and tries once more when the server says it is dead.
 */

/** Keep in step with `identity/src/web.js`. */
const SESSION_KEY = 'baldosa.session';
const TOKEN_URL = '/auth/token';
const CLIENT_ID = 'web';
/** Renew this long before the access token expires, so it does not die on the way. */
const RENEW_BEFORE_MS = 30_000;

interface Session {
  readonly access_token: string;
  readonly refresh_token: string;
  /** By this device's clock, in ms. */
  readonly expires_at: number;
}

function read(): Session | null {
  try {
    const s = JSON.parse(localStorage.getItem(SESSION_KEY) ?? 'null') as Partial<Session> | null;
    return s &&
      typeof s.access_token === 'string' &&
      typeof s.refresh_token === 'string' &&
      typeof s.expires_at === 'number'
      ? (s as Session)
      : null;
  } catch {
    return null; // storage blocked, or not ours: signed out
  }
}

/** Forgets the session on this browser (every app and tab). */
export function forgetSession(): void {
  try {
    localStorage.removeItem(SESSION_KEY);
  } catch {
    // Storage is blocked: there was nothing to forget.
  }
}

const usable = (s: Session): boolean => Date.now() < s.expires_at - RENEW_BEFORE_MS;

/** One renewal at a time, across tabs where the browser can: the refresh token changes on every use. */
let queue: Promise<unknown> = Promise.resolve();
function exclusively<T>(run: () => Promise<T>): Promise<T> {
  const locks = (navigator as { locks?: LockManager }).locks;
  if (locks) return locks.request(SESSION_KEY, run);
  const next = queue.then(run, run);
  queue = next.catch(() => undefined);
  return next;
}

/** A new access token in place of `dead`; `null` when the session is over. Throws when offline. */
function renew(dead: string): Promise<string | null> {
  return exclusively(async () => {
    const s = read();
    if (!s) return null;
    // Another request or tab renewed it while this one waited.
    if (s.access_token !== dead && usable(s)) return s.access_token;
    const res = await globalThis.fetch(TOKEN_URL, {
      method: 'POST',
      body: new URLSearchParams({
        grant_type: 'refresh_token',
        client_id: CLIENT_ID,
        refresh_token: s.refresh_token,
      }),
    });
    if (res.status === 400) {
      if (read()?.refresh_token === s.refresh_token) forgetSession();
      return null;
    }
    if (!res.ok) throw new Error(`POST ${TOKEN_URL}: ${res.status}`);
    const t = (await res.json()) as {
      access_token: string;
      refresh_token: string;
      expires_in: number;
    };
    // Signed out in the meantime: do not bring the session back.
    if (!read()) return null;
    const next: Session = {
      access_token: t.access_token,
      refresh_token: t.refresh_token,
      expires_at: Date.now() + t.expires_in * 1000,
    };
    localStorage.setItem(SESSION_KEY, JSON.stringify(next));
    return next.access_token;
  });
}

/** Whether a `401` is about the token (the gateway's or identity's), not about who may do what. */
async function tokenIsDead(res: Response): Promise<boolean> {
  if (res.status !== 401) return false;
  try {
    const error = ((await res.clone().json()) as { error?: unknown } | null)?.error;
    const code = typeof error === 'string' ? error : (error as { code?: unknown } | null)?.code;
    return code === 'invalid_token';
  } catch {
    return false;
  }
}

/** `fetch`, signed in when this browser is. Other origins (the bucket, uploads) never see the token. */
export const webFetch: typeof fetch = async (input, init) => {
  const url = new URL(input instanceof Request ? input.url : input, location.href);
  const session = url.origin === location.origin ? read() : null;
  if (!session) return globalThis.fetch(input, init);
  const send = (token: string | null): Promise<Response> => {
    const headers = new Headers(
      init?.headers ?? (input instanceof Request ? input.headers : undefined),
    );
    if (token) headers.set('Authorization', `Bearer ${token}`);
    return globalThis.fetch(input, { ...init, headers });
  };
  const token = usable(session) ? session.access_token : await renew(session.access_token);
  const res = await send(token);
  if (!token || !(await tokenIsDead(res))) return res;
  // Ended elsewhere, or the server's key changed: once more, signed in again or as a visitor. Nothing
  // happened on the server yet, so a write is safe to repeat.
  return send(await renew(token));
};

/** Ends this browser's session on the server, and here. */
export async function endSession(fetchFn: typeof fetch, signOutUrl: string): Promise<Response> {
  const res = await fetchFn(signOutUrl, {
    method: 'POST',
    headers: { Accept: 'application/json' },
  });
  if (res.ok) forgetSession();
  return res;
}
