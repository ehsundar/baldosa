import { afterEach, describe, expect, it, vi } from 'vitest';
import { applyResult, runAction } from '@ehsandar/bui';
import { ApiClient, type SessionUser } from '../api';
import type { Screen } from '@ehsandar/bui';
import { AuthController } from './auth';
import type { Tile } from '../grid/math';
import {
  codeRoute,
  Navigator,
  SIGN_IN_ROUTE,
  screenSearch,
  urlForRoute,
  type WallPort,
  withContext,
} from './navigator';

/** A History stand-in: `back()` moves the index and calls `onPop` like a `popstate` would. */
class FakeHistory {
  stack: { state: unknown; url: string }[] = [{ state: null, url: '/' }];
  index = 0;
  onPop: () => void = () => undefined;

  get state(): unknown {
    return this.stack[this.index]?.state ?? null;
  }
  get url(): string {
    return this.stack[this.index]?.url ?? '/';
  }
  pushState(state: unknown, _t: string, url: string): void {
    this.stack = this.stack.slice(0, this.index + 1);
    this.stack.push({ state, url });
    this.index += 1;
  }
  replaceState(state: unknown, _t: string, url: string): void {
    this.stack[this.index] = { state, url };
  }
  back(): void {
    if (this.index === 0) return;
    this.index -= 1;
    this.onPop();
  }
}

function screen(route: string, extra: Partial<Screen> = {}): Screen {
  return { bui: '1.0', id: route, route, presentation: 'push', title: route, ...extra };
}

const flush = async (): Promise<void> => {
  for (let i = 0; i < 5; i += 1) await new Promise((r) => setTimeout(r, 0));
};

function setUp(responses: Record<string, Response | (() => Response)> = {}) {
  const history = new FakeHistory();
  const location = {
    get pathname() {
      return history.url.split('?')[0] ?? '/';
    },
    get search() {
      const q = history.url.split('?')[1];
      return q ? `?${q}` : '';
    },
  };
  const requests: string[] = [];
  const fetchFn = vi.fn((url: string) => {
    requests.push(url);
    const path = url.replace('https://api.test', '');
    const r = responses[path];
    if (!r) return Promise.resolve(new Response('{}', { status: 404 }));
    return Promise.resolve(typeof r === 'function' ? r() : r.clone());
  }) as unknown as typeof fetch;
  const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
  const auth = new AuthController(api, 'https://api.test/auth/logout', fetchFn);
  const ui = {
    toast: vi.fn(),
    confirm: vi.fn(() => Promise.resolve(true)),
    openUrl: vi.fn(),
    share: vi.fn(() => Promise.resolve()),
    copy: vi.fn(() => Promise.resolve(true)),
  };
  const loadTile = vi.fn((t: { x: number; y: number }) =>
    Promise.resolve(
      screen(`/tile/${t.x}/${t.y}`, {
        presentation: 'sheet',
        refresh: { keys: [`tile:${t.x}:${t.y}`] },
      }),
    ),
  );
  const leaveToSignIn = vi.fn();
  const nav = new Navigator({
    api,
    auth,
    history,
    location,
    ui,
    leaveToSignIn,
    loadTile,
    onChange: () => undefined,
  });
  history.onPop = () => {
    nav.syncFromLocation();
  };
  const wall: WallPort = {
    goTo: vi.fn((t: Tile) => {
      nav.openTile(t);
    }),
    deselect: vi.fn(() => {
      nav.openTile(null);
    }),
    focus: vi.fn(),
    published: vi.fn(),
    refreshChunks: vi.fn(),
    homeUrl: () => '/@0,0',
  };
  nav.setWall(wall);
  return { nav, history, requests, auth, ui, wall, loadTile, leaveToSignIn };
}

const json = (doc: unknown, init?: ResponseInit) => new Response(JSON.stringify(doc), init);

describe('Navigator', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('pushes screens with history state and pops them with Back', async () => {
    const { nav, history } = setUp({
      '/v1/ui/screens/wallet': json(screen('/wallet')),
      '/v1/ui/screens/me': json(screen('/me')),
    });
    await nav.navigate('/wallet', null);
    await nav.navigate('/me', null);
    expect(nav.stack.map((e) => e.route)).toEqual(['/wallet', '/me']);
    expect(history.url).toBe('/me');
    expect(history.state).toEqual({ tiles: 'screen', depth: 2 });
    nav.dismiss();
    expect(nav.stack.map((e) => e.route)).toEqual(['/wallet']);
    expect(history.url).toBe('/wallet');
    nav.dismiss();
    expect(nav.stack).toHaveLength(0);
    expect(history.url).toBe('/');
  });

  it('honours replace and root presentations', async () => {
    const { nav, history } = setUp({
      '/v1/ui/screens/a': json(screen('/a')),
      '/v1/ui/screens/b': json(screen('/b')),
      '/v1/ui/screens/update': json(screen('/update', { presentation: 'root' })),
    });
    await nav.navigate('/a', null);
    await nav.navigate('/b', 'replace');
    expect(nav.stack.map((e) => e.route)).toEqual(['/b']);
    expect(history.stack).toHaveLength(2);
    await nav.navigate('/update', null);
    expect(nav.stack.map((e) => [e.route, e.presentation])).toEqual([['/update', 'root']]);
  });

  it('keeps a replacing screen when an earlier refresh of the old route lands late', async () => {
    // rental.create: `invalidate` re-fetches /rent (it depends on its tile), then
    // `then: navigate(replace)` swaps in the listing editor before that re-fetch returns.
    let release: (r: Response) => void = () => undefined;
    let rentCalls = 0;
    const { nav } = setUp({
      '/v1/ui/screens/rent/0/1': (() => {
        rentCalls += 1;
        if (rentCalls === 1) return json(screen('/rent/0/1', { refresh: { keys: ['tile:0:1'] } }));
        return new Promise<Response>((r) => {
          release = r;
        });
      }) as unknown as () => Response,
      '/v1/ui/screens/listing/edit': json(screen('/listing/edit')),
    });
    await nav.navigate('/rent/0/1', null);
    nav.invalidate(['tile:0:1']);
    await nav.navigate('/listing/edit', 'replace');
    release(json(screen('/rent/0/1', { refresh: { keys: ['tile:0:1'] } })));
    await flush();
    expect(nav.stack.map((e) => [e.route, e.screen?.route])).toEqual([
      ['/listing/edit', '/listing/edit'],
    ]);
  });

  it('restores a deep link on reload without pushing', async () => {
    const { nav, history } = setUp({ '/v1/ui/screens/me': json(screen('/me')) });
    history.replaceState(null, '', '/me');
    expect(nav.syncFromLocation()).toBe(true);
    await flush();
    expect(nav.stack.map((e) => e.route)).toEqual(['/me']);
    expect(history.stack).toHaveLength(1);
    // Closing a screen that has no history entry goes back to the wall URL.
    nav.dismiss();
    expect(nav.stack).toHaveLength(0);
    expect(history.url).toBe('/@0,0');
  });

  it('opens the tile sheet from the wall selection and closes it by deselecting', async () => {
    const { nav, wall, loadTile } = setUp();
    nav.openTile({ x: 3, y: -4 });
    await flush();
    expect(loadTile).toHaveBeenCalledWith({ x: 3, y: -4 });
    expect(nav.top?.screen?.route).toBe('/tile/3/-4');
    nav.dismiss();
    expect(wall.deselect).toHaveBeenCalled();
    expect(nav.stack).toHaveLength(0);
  });

  it('routes /tile/x/y through the wall', async () => {
    const { nav, wall } = setUp();
    await nav.navigate('/tile/3/-4', null);
    expect(wall.goTo).toHaveBeenCalledWith({ x: 3, y: -4 });
    expect(nav.top?.kind).toBe('tile');
  });

  it('re-fetches screens whose keys are invalidated and refreshes chunks', async () => {
    let version = 1;
    const { nav, requests, wall, loadTile } = setUp({
      '/v1/ui/screens/wallet': () =>
        json(screen('/wallet', { title: `v${version}`, refresh: { keys: ['wallet'] } })),
    });
    nav.openTile({ x: 3, y: -4 });
    await nav.navigate('/wallet', null);
    version = 2;
    nav.invalidate(['wallet', 'chunk:0:-1']);
    await flush();
    expect(requests.filter((u) => u.endsWith('/wallet'))).toHaveLength(2);
    expect(nav.top?.screen?.title).toBe('v2');
    expect(wall.refreshChunks).toHaveBeenCalled();
    expect(loadTile).toHaveBeenCalledTimes(1);
    nav.invalidate(['tile:3:-4']);
    await flush();
    expect(loadTile).toHaveBeenCalledTimes(2);
  });

  it('a tile sheet always follows its own tile key; tile keys refresh the wall', async () => {
    const { nav, wall, loadTile } = setUp({});
    nav.openTile({ x: 3, y: -4 });
    await flush();
    expect(loadTile).toHaveBeenCalledTimes(1);
    nav.invalidate(['tile:3:-4']);
    await flush();
    expect(loadTile).toHaveBeenCalledTimes(2);
    expect(wall.refreshChunks).toHaveBeenCalledTimes(1);
    nav.invalidate(['wallet', 'listing:0193abcd']);
    await flush();
    expect(loadTile).toHaveBeenCalledTimes(2);
    expect(wall.refreshChunks).toHaveBeenCalledTimes(1);
  });

  it('applies published chunk versions before re-fetching invalidated screens', async () => {
    const { nav, wall } = setUp({});
    const order: string[] = [];
    vi.mocked(wall.published).mockImplementation(() => order.push('published'));
    vi.mocked(wall.refreshChunks).mockImplementation(() => order.push('refresh'));
    await applyResult(
      { status: 'ok', invalidate: ['tile:3:-4', 'chunk:0:-1'], published: { 'chunk:0,-1': 43 } },
      { host: nav, scope: null, form: null, source: {} },
    );
    expect(wall.published).toHaveBeenCalledWith({ 'chunk:0,-1': 43 });
    expect(order).toEqual(['published', 'refresh']);
  });

  it('asks to sign in on 401, then runs the follow-up', async () => {
    let signedIn = false;
    const user: SessionUser = {
      id: 'u1',
      email: 'a@b.test',
      display_name: 'Ana',
      avatar_url: null,
      role: 'member',
    };
    const { nav, auth } = setUp({
      '/v1/ui/screens/me': () => (signedIn ? json(screen('/me')) : json({}, { status: 401 })),
    });
    await nav.navigate('/me', null);
    expect(nav.top?.route).toBe(SIGN_IN_ROUTE);
    expect(nav.top?.screen?.body?.some((c) => c.type === 'native')).toBe(true);
    signedIn = true;
    auth.set(user);
    await flush();
    expect(nav.stack.map((e) => e.route)).toEqual(['/me']);
  });

  it('sends the platform sign-in back to the screen that asked for it', async () => {
    const { nav } = setUp({
      '/v1/ui/screens/me': json({}, { status: 401 }),
      '/v1/ui/screens/wallet': json(screen('/wallet')),
    });
    expect(nav.signInReturnRoute()).toBe('/@0,0');
    await nav.navigate('/me', null);
    expect(nav.top?.route).toBe(SIGN_IN_ROUTE);
    expect(nav.signInReturnRoute()).toBe('/me');
  });

  it('goes straight to the sign-in page from a sign-in button', async () => {
    const { nav, leaveToSignIn } = setUp({ '/v1/ui/screens/wallet': json(screen('/wallet')) });
    // "Sign in to buy" on a free tile.
    nav.signIn({ type: 'navigate', route: '/rent/0/0' });
    expect(leaveToSignIn).toHaveBeenLastCalledWith('/rent/0/0');
    // The dock's "Sign in": back to the wall.
    nav.signIn(null);
    expect(leaveToSignIn).toHaveBeenLastCalledWith('/@0,0');
    // On a screen: back to it.
    await nav.navigate('/wallet', null);
    nav.signIn(null);
    expect(leaveToSignIn).toHaveBeenLastCalledWith('/wallet');
    expect(nav.stack.map((e) => e.route)).toEqual(['/wallet']);
  });

  it('asks first when an action finds the session ended, and keeps the form underneath', async () => {
    const { nav, leaveToSignIn } = setUp({
      '/v1/ui/screens/report/1': json(screen('/report/1')),
      '/v1/ui/actions/listing.report': json({}, { status: 401 }),
    });
    await nav.navigate('/report/1', null);
    await runAction(
      { type: 'call', action_id: 'listing.report', params: {} },
      { host: nav, scope: null, form: null, source: {} },
    );
    expect(leaveToSignIn).not.toHaveBeenCalled();
    expect(nav.stack.map((e) => e.route)).toEqual(['/report/1', SIGN_IN_ROUTE]);
    expect(nav.signInReturnRoute()).toBe('/report/1');
  });

  it('never leaves by itself when a screen needs a sign-in', async () => {
    const { nav, leaveToSignIn } = setUp({ '/v1/ui/screens/me': json({}, { status: 401 }) });
    await nav.navigate('/me', null);
    expect(nav.top?.route).toBe(SIGN_IN_ROUTE);
    expect(leaveToSignIn).not.toHaveBeenCalled();
  });

  it('signs out: closes screens and confirms with a toast', async () => {
    const { nav, ui, history } = setUp({
      '/v1/ui/screens/me': json(screen('/me')),
      '/auth/logout': new Response(null, { status: 204 }),
    });
    await nav.navigate('/me', null);
    await nav.signOut();
    expect(nav.stack).toHaveLength(0);
    expect(history.url).toBe('/@0,0');
    expect(ui.toast).toHaveBeenCalledWith({ text: 'Signed out.', tone: 'neutral' });
  });

  it('grid_focus closes everything and flies the wall', async () => {
    const { nav, wall } = setUp({ '/v1/ui/screens/me': json(screen('/me')) });
    await nav.navigate('/me', null);
    nav.gridFocus(3, -4, 'close');
    expect(nav.stack).toHaveLength(0);
    expect(wall.focus).toHaveBeenCalledWith({ x: 3, y: -4 }, 'close');
  });

  it('serves 304 from the cache', async () => {
    let calls = 0;
    const { nav } = setUp({
      '/v1/ui/screens/me': () => {
        calls += 1;
        return calls === 1
          ? json(screen('/me', { refresh: { on_appear: true } }), { headers: { ETag: '"1"' } })
          : new Response(null, { status: 304 });
      },
    });
    const first = await nav.fetchScreen('/me');
    const second = await nav.fetchScreen('/me');
    expect(second).toBe(first);
  });

  it('keeps shell parameters out of screen routes but in URLs', () => {
    expect(screenSearch('?fixture=64&rental=r-1')).toBe('?rental=r-1');
    expect(screenSearch('?fixture=64')).toBe('');
    expect(urlForRoute('/listing/edit?rental=r-1', '?fixture=64')).toBe(
      '/listing/edit?rental=r-1&fixture=64',
    );
    expect(urlForRoute('/me', '')).toBe('/me');
  });

  it('opens the code screen for a link to a code', () => {
    expect(codeRoute('/code/SPRING30')).toBe('/coins/code?code=SPRING30');
    expect(codeRoute('/coins')).toBeNull();
  });
});

describe('where a screen is opened from', () => {
  it('is told to the screens that use it', () => {
    expect(withContext('/contact', '/tile/3/-4', false)).toBe('/contact?about=%2Ftile%2F3%2F-4');
    expect(withContext('/contact?about=/rent/1/2', '/me', false)).toBe('/contact?about=/rent/1/2');
    expect(withContext('/me', '/@0,0', true)).toBe('/me?installed=1');
    expect(withContext('/me', '/@0,0', false)).toBe('/me');
  });
});
