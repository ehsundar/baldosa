import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { AdminApp, navFor, parseRegistry, parseSection, probe, type RegisteredApp } from './admin';

const apps: RegisteredApp[] = [
  { id: 'platform', name: 'Platform', path: '/admin', api: '/auth/admin' },
  { id: 'tiles', name: 'Baldosa', path: '/tiles', api: '/tiles/api' },
  { id: 'cms', name: 'CMS', path: '/c', api: '/c/api' },
  { id: 'todos', name: 'Tasks', path: '/todos', api: '/todos/api' },
];

const section = (app: string, name: string, routes: string[]) => ({
  admin: 1,
  app,
  name,
  icon: 'admin',
  home: '/admin',
  entries: routes.map((route) => ({ label: `${name} ${route}`, route, icon: 'user' })),
});

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

/** The platform: people may see Platform and Baldosa; the CMS says no; Tasks is down. */
function fakeFetch(calls: string[]): typeof fetch {
  return (input) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    calls.push(url);
    if (url === '/auth/admin/apps') return Promise.resolve(json(200, { apps }));
    if (url === '/auth/admin/v1/admin')
      return Promise.resolve(
        json(200, section('platform', 'Platform', ['/admin', '/admin/users'])),
      );
    if (url === '/tiles/api/v1/admin')
      return Promise.resolve(
        json(200, section('tiles', 'Baldosa', ['/admin/vouchers', '/tile/1/2'])),
      );
    if (url === '/c/api/v1/admin') return Promise.resolve(json(403, { error: 'forbidden' }));
    if (url === '/todos/api/v1/admin') return Promise.resolve(new Response('', { status: 502 }));
    if (url.startsWith('/auth/admin/v1/ui/screens/admin'))
      return Promise.resolve(
        json(200, {
          bui: '1.0',
          id: 'overview',
          route: '/admin',
          title: 'Platform overview',
          presentation: 'root',
          body: [],
        }),
      );
    if (url === '/auth/session') return Promise.resolve(json(401, {}));
    return Promise.resolve(json(404, {}));
  };
}

afterEach(() => {
  history.replaceState(null, '', '/');
});

describe('admin site', () => {
  it('reads the registry and sections defensively', () => {
    expect(
      parseRegistry({ apps: [...apps, { id: 'Bad', name: 'x', path: '/x', api: '/x' }] }),
    ).toEqual(apps);
    expect(parseRegistry(null)).toEqual([]);
    expect(parseSection({ app: 'x' })).toBeNull();
    expect(parseSection(section('x', 'X', ['/admin', 'not a route']))?.entries).toHaveLength(1);
  });

  it('turns sections into grouped navigation under each app', () => {
    const nav = navFor([
      {
        app: apps[1]!,
        kind: 'section',
        section: parseSection(
          section('tiles', 'Baldosa', ['/admin', '/admin/users', '/elsewhere']),
        )!,
      },
      { app: apps[2]!, kind: 'none' },
      { app: apps[3]!, kind: 'offline' },
    ]);
    expect(nav.map((n) => [n.group, n.route, n.note])).toEqual([
      ['Baldosa', '/tiles', undefined],
      ['Baldosa', '/tiles/users', undefined],
      ['Tasks', '/todos', 'Offline'],
    ]);
  });

  it('treats 401/403/404 as no section and anything else as offline', async () => {
    const calls: string[] = [];
    const f = fakeFetch(calls);
    expect((await probe(apps[2]!, f)).kind).toBe('none');
    expect((await probe(apps[3]!, f)).kind).toBe('offline');
    expect((await probe(apps[0]!, f)).kind).toBe('section');
    const broken: typeof fetch = () => Promise.reject(new Error('down'));
    expect((await probe(apps[0]!, broken)).kind).toBe('offline');
  });

  it('shows every section the person may see, opening the first one at home', async () => {
    history.replaceState(null, '', '/admin/');
    const calls: string[] = [];
    render(
      <AdminApp config={{ basePath: '/admin/', version: 'test', fetchFn: fakeFetch(calls) }} />,
    );
    await screen.findByText('Platform overview');
    const nav = screen.getAllByRole('navigation', { name: 'Main' })[0]!;
    expect(within(nav).getByText('Baldosa')).toBeTruthy();
    expect(within(nav).getByText('Offline')).toBeTruthy();
    expect(within(nav).queryByText('CMS')).toBeNull();
    // `/tile/1/2` is not an admin route: it is not offered.
    expect(within(nav).queryByText('Baldosa /tile/1/2')).toBeNull();
    await waitFor(() => {
      expect(calls).toContain('/auth/admin/v1/ui/screens/admin');
    });
  });

  it('shows a part of another app and follows its links there', async () => {
    history.replaceState(null, '', '/admin/tiles');
    const calls: string[] = [];
    const shown = (id: string, title: string, body: unknown[]) =>
      json(200, { bui: '1.8', id, route: '/admin', title, presentation: 'push', body });
    const link = (title: string, route: string) => ({
      type: 'row',
      title,
      action: { type: 'navigate', route },
    });
    const base = fakeFetch(calls);
    const f: typeof fetch = (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      const fallback = { type: 'text', text: 'Not now' };
      if (url === '/tiles/api/v1/ui/screens/admin') {
        const embed = (route: string) => ({ type: 'embed', route, fallback });
        const body = [embed('/admin/~platform/waiting'), embed('/admin/~cms/waiting')];
        return Promise.resolve(shown('today', 'Today', body));
      }
      if (url === '/auth/admin/v1/ui/screens/admin/waiting')
        return Promise.resolve(
          shown('waiting', 'Waiting', [
            link('Leila', '/admin/~platform/users'),
            link('Her tile', '/~tiles/@3,1'),
          ]),
        );
      return base(input, init);
    };
    const open = vi.spyOn(window, 'open').mockReturnValue(null);
    render(<AdminApp config={{ basePath: '/admin/', version: 'test', fetchFn: f }} />);
    // An app they may not see leaves the line that says so.
    expect(await screen.findByText('Not now')).toBeTruthy();
    fireEvent.click(await screen.findByRole('button', { name: /Her tile/ }));
    await waitFor(() => {
      expect(open).toHaveBeenCalledWith('/tiles/@3,1', '_blank', expect.anything());
    });
    fireEvent.click(screen.getByRole('button', { name: /Leila/ }));
    await waitFor(() => {
      expect(location.pathname).toBe('/admin/platform/users');
    });
    open.mockRestore();
  });

  it('asks a signed-out person to sign in', async () => {
    const f: typeof fetch = () => Promise.resolve(json(401, {}));
    render(<AdminApp config={{ basePath: '/admin/', version: 'test', fetchFn: f }} />);
    await screen.findByText('Sign in to continue');
  });
});
