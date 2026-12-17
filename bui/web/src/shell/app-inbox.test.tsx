import { render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { BuiApp, type AppConfig } from './app';

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

const home = {
  bui: '1.0',
  id: 'home',
  route: '/',
  title: 'Home',
  presentation: 'root',
  body: [],
};

function fakeFetch(opts: { signedIn: boolean; unread: Response | null }): {
  fetchFn: typeof fetch;
  calls: string[];
} {
  const calls: string[] = [];
  const fetchFn: typeof fetch = (input) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    calls.push(url);
    if (url === '/auth/session')
      return Promise.resolve(
        opts.signedIn
          ? json(200, { user: { id: 'u1', email: 'ana@example.com', name: 'Ana' } })
          : json(401, {}),
      );
    if (url === '/app/api/v1/inbox/unread')
      return Promise.resolve(opts.unread ?? json(404, { error: 'not_found' }));
    if (url.startsWith('/app/api/v1/ui/screens/')) return Promise.resolve(json(200, home));
    return Promise.resolve(json(404, {}));
  };
  return { fetchFn, calls };
}

function config(fetchFn: typeof fetch, inbox: AppConfig['inbox']): AppConfig {
  return {
    appId: 'app',
    name: 'App',
    basePath: '/app/',
    apiBaseUrl: '/app/api',
    version: '1.0.0',
    theme: false,
    inbox,
    fetchFn,
  };
}

afterEach(() => {
  history.replaceState(null, '', '/');
});

describe('the inbox bell', () => {
  it('shows the unread count of a signed-in person and links to the inbox', async () => {
    history.replaceState(null, '', '/app/');
    const { fetchFn } = fakeFetch({
      signedIn: true,
      unread: json(200, { unread: 12, poll_secs: 60 }),
    });
    render(<BuiApp config={config(fetchFn, true)} />);
    const bells = await screen.findAllByRole('link', { name: 'Inbox, 12 unread' });
    expect(bells.length).toBeGreaterThan(0);
    expect(bells[0]?.getAttribute('href')).toBe('/app/inbox');
    expect(bells[0]?.textContent).toContain('9+');
  });

  it('is hidden when the app has no inbox mount', async () => {
    history.replaceState(null, '', '/app/');
    const { fetchFn, calls } = fakeFetch({ signedIn: true, unread: null });
    render(<BuiApp config={config(fetchFn, true)} />);
    await waitFor(() => {
      expect(calls).toContain('/app/api/v1/inbox/unread');
    });
    await screen.findByText('Home');
    expect(screen.queryByRole('link', { name: /^Inbox/ })).toBeNull();
  });

  it('never asks when signed out or when the app has no inbox option', async () => {
    history.replaceState(null, '', '/app/');
    const signedOut = fakeFetch({ signedIn: false, unread: json(200, { unread: 1 }) });
    render(<BuiApp config={config(signedOut.fetchFn, true)} />);
    await screen.findAllByRole('button', { name: 'Sign in' });
    const off = fakeFetch({ signedIn: true, unread: json(200, { unread: 1 }) });
    render(<BuiApp config={config(off.fetchFn, undefined)} />);
    await screen.findAllByRole('button', { name: 'Account' });
    expect(signedOut.calls).not.toContain('/app/api/v1/inbox/unread');
    expect(off.calls).not.toContain('/app/api/v1/inbox/unread');
  });
});
