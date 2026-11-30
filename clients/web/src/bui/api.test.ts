import { describe, expect, it, vi } from 'vitest';
import { ApiClient, HttpError, fetchPublicScreen, isRoute } from './api';
import { linkHref } from './elements/content';

function client(response: () => Response) {
  const fetchFn = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(() =>
    Promise.resolve(response()),
  );
  const api = new ApiClient({
    apiBaseUrl: 'https://api.test',
    fetchFn: fetchFn as unknown as typeof fetch,
    islands: ['sign_in', 'tile_preview'],
  });
  return { api, fetchFn };
}

const screen = { bui: '1.0', id: 'me', route: '/me', presentation: 'push' };

describe('ApiClient', () => {
  it('sends capability headers and the cookie on screen requests, and revalidates with ETag', async () => {
    const { api, fetchFn } = client(
      () => new Response(JSON.stringify(screen), { headers: { ETag: '"v1"' } }),
    );
    const res = await api.screen('/me', '"v0"');
    expect(res).toEqual({ kind: 'screen', screen, etag: '"v1"' });
    const [url, init] = fetchFn.mock.calls[0] ?? [];
    expect(url).toBe('https://api.test/v1/ui/screens/me');
    expect(init?.credentials).toBe('include');
    expect(init?.headers).toMatchObject({
      'Baldosa-UI': '1.0',
      'Baldosa-Islands': 'sign_in,tile_preview',
      'If-None-Match': '"v0"',
    });
    expect((init?.headers as Record<string, string>)['Baldosa-Client']).toMatch(
      /^web\/\d+\.\d+\.\d+$/u,
    );
  });

  it('answers 304 as not modified', async () => {
    const { api } = client(() => new Response(null, { status: 304 }));
    expect(await api.screen('/me', '"v1"')).toEqual({ kind: 'not_modified' });
  });

  it('refuses non-route paths', async () => {
    const { api, fetchFn } = client(() => new Response('{}'));
    await expect(api.screen('//evil.test/x')).rejects.toThrow();
    expect(fetchFn).not.toHaveBeenCalled();
  });

  it('posts actions with CSRF, JSON body and the idempotency key', async () => {
    const { api, fetchFn } = client(() => new Response(JSON.stringify({ status: 'ok' })));
    expect(await api.action('rental.create', { x: 3 }, 'key-1')).toEqual({ status: 'ok' });
    const [url, init] = fetchFn.mock.calls[0] ?? [];
    expect(url).toBe('https://api.test/v1/ui/actions/rental.create');
    expect(init?.method).toBe('POST');
    expect(init?.body).toBe('{"x":3}');
    expect(init?.headers).toMatchObject({
      'Idempotency-Key': 'key-1',
      'X-Baldosa-Client': 'web',
      'Content-Type': 'application/json',
    });
  });

  it('turns transport failures into HttpError with the error code', async () => {
    const { api } = client(
      () => new Response(JSON.stringify({ error: { code: 'rate_limited' } }), { status: 429 }),
    );
    const err: unknown = await api.action('a.b', {}, 'k').catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HttpError);
    expect((err as HttpError).code).toBe('rate_limited');
  });

  it('reads the session: user, or null on 401', async () => {
    const user = {
      id: 'u1',
      email: 'a@b.test',
      display_name: 'Ana',
      avatar_url: null,
      role: 'member',
    };
    expect(await client(() => new Response(JSON.stringify({ user }))).api.session()).toEqual(user);
    expect(await client(() => new Response('{}', { status: 401 })).api.session()).toBeNull();
  });

  it('signs in with Google (token + nonce, client web) and in dev mode', async () => {
    const user = {
      id: 'u1',
      email: 'a@b.test',
      display_name: 'Ana',
      avatar_url: null,
      role: 'admin',
    };
    const { api, fetchFn } = client(() => new Response(JSON.stringify({ user })));
    await api.signInWithGoogle('jwt', 'n-1');
    await api.signInDev('a@b.test', '');
    const [gUrl, gInit] = fetchFn.mock.calls[0] ?? [];
    expect(gUrl).toBe('https://api.test/v1/auth/google');
    expect(JSON.parse(gInit?.body as string)).toEqual({
      id_token: 'jwt',
      nonce: 'n-1',
      client: 'web',
    });
    expect(gInit?.headers).toMatchObject({ 'X-Baldosa-Client': 'web' });
    const [dUrl, dInit] = fetchFn.mock.calls[1] ?? [];
    expect(dUrl).toBe('https://api.test/v1/auth/dev');
    expect(JSON.parse(dInit?.body as string)).toEqual({ email: 'a@b.test', client: 'web' });
  });

  it('reads public screens without credentials or custom headers', async () => {
    const fetchFn = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(() =>
      Promise.resolve(new Response(JSON.stringify(screen))),
    );
    await fetchPublicScreen(
      fetchFn as unknown as typeof fetch,
      'https://cdn.test/l/x/r1.bui-1.json',
    );
    expect(fetchFn.mock.calls[0]?.[1]).toEqual({ credentials: 'omit' });
  });

  it('fetches a sign-in nonce with a CSRF-protected POST', async () => {
    const { api, fetchFn } = client(
      () => new Response(JSON.stringify({ nonce: 'n-1', expires_at: '2026-12-01T00:10:00Z' })),
    );
    expect(await api.signInNonce()).toEqual({ nonce: 'n-1', expires_at: '2026-12-01T00:10:00Z' });
    const [url, init] = fetchFn.mock.calls[0] ?? [];
    expect(url).toBe('https://api.test/v1/auth/nonce');
    expect(init?.method).toBe('POST');
    expect(init?.credentials).toBe('include');
    expect(init?.headers).toMatchObject({ 'X-Baldosa-Client': 'web' });
    await expect(client(() => new Response('{}')).api.signInNonce()).rejects.toThrow(
      'did not return a nonce',
    );
  });
});

describe('routes', () => {
  it('accept plain paths and refuse what the server refuses', () => {
    for (const ok of ['/me', '/tile/3/-4', '/listing/edit?rental=01', '/@3,-4'])
      expect(isRoute(ok), ok).toBe(true);
    for (const bad of [
      '',
      'me',
      '//evil.example',
      '/\\evil.example',
      '/a\\b',
      '/a b',
      '/a\tb',
      '/a\nb',
      '/\u0000x',
      '/\u007fx',
      '/\u00a0x',
      '/\u2028x',
      'https://evil.example',
      null,
      42,
    ])
      expect(isRoute(bad), JSON.stringify(bad)).toBe(false);
  });

  it('give navigate links an href only for valid routes', () => {
    expect(linkHref({ type: 'navigate', route: '/me' })).toBe('/me');
    expect(linkHref({ type: 'navigate', route: '//evil.example' })).toBeNull();
    expect(linkHref({ type: 'navigate', route: '/\\evil.example' })).toBeNull();
    expect(linkHref({ type: 'navigate', route: 'javascript:alert(1)' })).toBeNull();
    expect(linkHref({ type: 'navigate', route: 7 })).toBeNull();
    expect(linkHref({ type: 'open_url', url: 'https://example.org/' })).toBe(
      'https://example.org/',
    );
    expect(linkHref({ type: 'open_url', url: 'javascript:alert(1)' })).toBeNull();
  });
});
