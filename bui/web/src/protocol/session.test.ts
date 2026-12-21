import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { endSession, webFetch } from './session';

const KEY = 'baldosa.session';

function store(access: string, refresh: string, expiresInMs = 600_000): void {
  localStorage.setItem(
    KEY,
    JSON.stringify({
      access_token: access,
      refresh_token: refresh,
      expires_at: Date.now() + expiresInMs,
    }),
  );
}
const stored = () =>
  JSON.parse(localStorage.getItem(KEY) ?? 'null') as { refresh_token: string } | null;
const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

/** A server that knows one live access token and one refresh token. */
function server(live: { access: string | null; refresh: string | null }) {
  const seen: { path: string; auth: string | null; body: unknown }[] = [];
  let n = 0;
  const fetchFn = vi.fn((input: string | URL | Request, init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input, location.href);
    const auth = new Headers(init?.headers).get('Authorization');
    seen.push({ path: url.pathname, auth, body: init?.body });
    if (url.pathname === '/auth/token') {
      const given = (init?.body as URLSearchParams).get('refresh_token');
      if (given !== live.refresh) return Promise.resolve(json(400, { error: 'invalid_grant' }));
      n += 1;
      live.access = `a${n}`;
      live.refresh = `r${n}`;
      return Promise.resolve(
        json(200, { access_token: live.access, refresh_token: live.refresh, expires_in: 900 }),
      );
    }
    if (auth !== null && auth !== `Bearer ${live.access}`)
      return Promise.resolve(json(401, { error: 'invalid_token' }));
    return Promise.resolve(json(200, { as: auth }));
  });
  vi.stubGlobal('fetch', fetchFn);
  return { seen, renewals: () => seen.filter((s) => s.path === '/auth/token').length };
}

describe('webFetch', () => {
  beforeEach(() => {
    localStorage.clear();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('is a plain fetch when signed out', async () => {
    const s = server({ access: null, refresh: null });
    expect((await webFetch('/todos/api/x')).status).toBe(200);
    expect(s.seen).toEqual([{ path: '/todos/api/x', auth: null, body: undefined }]);
  });

  it('sends the token to our origin and to no other', async () => {
    const s = server({ access: 'a0', refresh: 'r0' });
    store('a0', 'r0');
    await webFetch('/todos/api/x', { headers: { Accept: 'application/json' } });
    await webFetch('https://cdn.example/world.json');
    expect(s.seen.map((r) => r.auth)).toEqual(['Bearer a0', null]);
  });

  it('renews an expiring token once for concurrent requests', async () => {
    const s = server({ access: 'a0', refresh: 'r0' });
    store('a0', 'r0', 5_000);
    const all = await Promise.all(['/a', '/b', '/c'].map((p) => webFetch(p)));
    expect(all.map((r) => r.status)).toEqual([200, 200, 200]);
    expect(s.renewals()).toBe(1);
    expect(stored()?.refresh_token).toBe('r1');
  });

  it('renews and repeats a request whose token the server refuses', async () => {
    const s = server({ access: 'other', refresh: 'r0' });
    store('a0', 'r0');
    const res = await webFetch('/x', { method: 'POST', body: '{"n":1}' });
    expect(await res.json()).toEqual({ as: 'Bearer a1' });
    expect(s.seen.filter((r) => r.path === '/x').map((r) => r.body)).toEqual([
      '{"n":1}',
      '{"n":1}',
    ]);
  });

  it('becomes a visitor when the session is over', async () => {
    server({ access: null, refresh: null });
    store('a0', 'r0');
    const res = await webFetch('/x');
    expect(await res.json()).toEqual({ as: null });
    expect(stored()).toBeNull();
  });

  it('leaves an app’s own 401 alone', async () => {
    const fetchFn = vi.fn(() => Promise.resolve(json(401, { error: { code: 'unauthenticated' } })));
    vi.stubGlobal('fetch', fetchFn);
    store('a0', 'r0');
    expect((await webFetch('/x')).status).toBe(401);
    expect(fetchFn).toHaveBeenCalledTimes(1);
    expect(stored()).not.toBeNull();
  });

  it('keeps the session when renewing fails for another reason', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(() => Promise.resolve(json(503, {}))),
    );
    store('a0', 'r0', 0);
    await expect(webFetch('/x')).rejects.toThrow('503');
    expect(stored()?.refresh_token).toBe('r0');
  });

  it('forgets the session on sign-out', async () => {
    const s = server({ access: 'a0', refresh: 'r0' });
    store('a0', 'r0');
    await endSession(webFetch, '/auth/logout');
    expect(s.seen).toEqual([{ path: '/auth/logout', auth: 'Bearer a0', body: undefined }]);
    expect(stored()).toBeNull();
  });
});
