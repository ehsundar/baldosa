import { afterEach, describe, expect, it, vi } from 'vitest';
import { FIXTURE_CONFIG } from '../grid/fixture';
import './baldosa-app';

async function until(check: () => boolean, ms = 2000): Promise<void> {
  const end = Date.now() + ms;
  while (!check()) {
    if (Date.now() > end) throw new Error('Timed out waiting for the shell.');
    await new Promise((r) => setTimeout(r, 5));
  }
}

async function mount() {
  const el = document.createElement('baldosa-app');
  document.body.append(el);
  await el.updateComplete;
  return el;
}

interface Call {
  url: string;
  init: RequestInit | undefined;
}

function stubFetch(handler: (url: string) => Response | Promise<Response>): Call[] {
  const calls: Call[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn((url: string, init?: RequestInit) => {
      calls.push({ url, init });
      return Promise.resolve(handler(url));
    }),
  );
  return calls;
}

describe('<baldosa-app>', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    document.body.innerHTML = '';
    history.replaceState(null, '', '/');
  });

  it('loads /v1/config, the session and the theme, then explains that WebGL2 is unavailable', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const calls = stubFetch((url) =>
      url.endsWith('/v1/config')
        ? new Response(JSON.stringify(FIXTURE_CONFIG))
        : url.endsWith('/v1/auth/session')
          ? new Response(JSON.stringify({ error: { code: 'unauthenticated' } }), { status: 401 })
          : new Response('{}', { status: 404 }),
    );
    const el = await mount();
    const root = el.shadowRoot;
    await until(() => root?.querySelector('[role="alert"]') != null);
    expect(calls[0]?.url).toBe('http://localhost:8080/v1/config');
    await until(() => calls.length >= 3);
    const session = calls.find((c) => c.url.endsWith('/v1/auth/session'));
    expect(session?.init?.credentials).toBe('include');
    const theme = calls.find((c) => c.url.endsWith('/v1/ui/theme'));
    const headers = theme?.init?.headers as Record<string, string>;
    expect(headers['Baldosa-UI']).toBe('1.0');
    expect(headers['Baldosa-Client']).toMatch(/^web\/\d+\.\d+\.\d+$/u);
    expect(headers['Baldosa-Islands']).toBe('sign_in,tile_preview,image_upload,colour_picker');
    expect(root?.querySelector('canvas')).not.toBeNull();
    // happy-dom has no WebGL2, so the shell must fall back gracefully.
    expect(root?.querySelector('[role="alert"]')?.textContent).toContain('WebGL2');
    // Signed out: the account chrome offers sign-in.
    await until(() => root?.querySelector('nav.tabs button') != null);
    const labels = [...(root?.querySelectorAll('nav.tabs button') ?? [])].map((b) =>
      b.textContent.trim(),
    );
    expect(labels).toEqual(['Wall', 'Sign in']);
  });

  it('shows an avatar button for a signed-in user that opens /me', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const calls = stubFetch((url) => {
      if (url.endsWith('/v1/config')) return new Response(JSON.stringify(FIXTURE_CONFIG));
      if (url.endsWith('/v1/auth/session')) {
        return new Response(
          JSON.stringify({
            user: {
              id: 'u1',
              email: 'ana@baldosa.test',
              display_name: 'Ana Pérez',
              avatar_url: null,
              role: 'member',
            },
          }),
        );
      }
      if (url.endsWith('/v1/ui/screens/me')) {
        return new Response(
          JSON.stringify({
            bui: '1.0',
            id: 'me',
            route: '/me',
            presentation: 'push',
            title: 'You',
            body: [],
          }),
        );
      }
      return new Response('{}', { status: 404 });
    });
    const el = await mount();
    const root = el.shadowRoot;
    await until(() => root?.querySelector('nav.tabs button[aria-label^="Your profile"]') != null);
    const avatar = root?.querySelector<HTMLButtonElement>(
      'nav.tabs button[aria-label^="Your profile"]',
    );
    expect(avatar?.textContent.replace(/\s+/g, ' ').trim()).toBe('APProfile');
    expect(avatar?.hasAttribute('aria-current')).toBe(false);
    expect(avatar?.getAttribute('aria-label')).toContain('Ana Pérez');
    avatar?.click();
    await until(() => calls.some((c) => c.url.endsWith('/v1/ui/screens/me')));
    await until(() => location.pathname === '/me');
    await until(() => avatar?.getAttribute('aria-current') === 'page');
    const panel = root?.querySelector('baldosa-panel');
    await until(() => panel?.shadowRoot?.querySelector('bui-screen') != null);
  });

  it('offers a retry when the server cannot be reached', async () => {
    stubFetch(() => Promise.reject(new TypeError('offline')));
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const el = await mount();
    await until(() => el.shadowRoot?.querySelector('[role="alert"]') != null);
    const alert = el.shadowRoot?.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain('could not reach');
    expect(alert?.querySelector('button')?.textContent).toContain('Try again');
  });
});
