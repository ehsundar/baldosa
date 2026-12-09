import { render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { AdminApp, navFor, parseRegistry, parseSection, probe, type RegisteredApp } from './admin';

const apps: RegisteredApp[] = [
  { id: 'platform', name: 'Platform', path: '/admin', api: '/auth/admin' },
  { id: 'baldosa', name: 'Baldosa', path: '/baldosa', api: '/baldosa/api' },
  { id: 'cms', name: 'CMS', path: '/cms', api: '/cms/api' },
  { id: 'finexito', name: 'Finexito', path: '/finexito', api: '/finexito/api' },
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

/** The platform: people may see Platform and Baldosa; the CMS says no; Finexito is down. */
function fakeFetch(calls: string[]): typeof fetch {
  return (input) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    calls.push(url);
    if (url === '/auth/admin/apps') return Promise.resolve(json(200, { apps }));
    if (url === '/auth/admin/v1/admin')
      return Promise.resolve(
        json(200, section('platform', 'Platform', ['/admin', '/admin/users'])),
      );
    if (url === '/baldosa/api/v1/admin')
      return Promise.resolve(
        json(200, section('baldosa', 'Baldosa', ['/admin/vouchers', '/tile/1/2'])),
      );
    if (url === '/cms/api/v1/admin') return Promise.resolve(json(403, { error: 'forbidden' }));
    if (url === '/finexito/api/v1/admin') return Promise.resolve(new Response('', { status: 502 }));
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
          section('baldosa', 'Baldosa', ['/admin', '/admin/users', '/elsewhere']),
        )!,
      },
      { app: apps[2]!, kind: 'none' },
      { app: apps[3]!, kind: 'offline' },
    ]);
    expect(nav.map((n) => [n.group, n.route, n.note])).toEqual([
      ['Baldosa', '/baldosa', undefined],
      ['Baldosa', '/baldosa/users', undefined],
      ['Finexito', '/finexito', 'Offline'],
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

  it('asks a signed-out person to sign in', async () => {
    const f: typeof fetch = () => Promise.resolve(json(401, {}));
    render(<AdminApp config={{ basePath: '/admin/', version: 'test', fetchFn: f }} />);
    await screen.findByText('Sign in to continue');
  });
});
