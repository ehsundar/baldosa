import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { BuiApp } from './app';

const json = (body: unknown) =>
  new Response(JSON.stringify(body), { headers: { 'Content-Type': 'application/json' } });

const doc = (id: string, route: string, presentation: string, body: unknown[]) => ({
  bui: '1.0',
  id,
  route,
  title: id,
  presentation,
  body,
});

const home = doc('Home', '/', 'root', [
  { type: 'button', label: 'New task', action: { type: 'navigate', route: '/new' } },
]);
const sheet = doc('A new task', '/new', 'sheet', []);

const fetchFn: typeof fetch = (input) => {
  const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
  if (url.startsWith('/app/api/v1/ui/screens/'))
    return Promise.resolve(json(url.includes('new') ? sheet : home));
  return Promise.resolve(new Response('{}', { status: 404 }));
};

// A phone: sheets come from the bottom.
beforeEach(() => {
  vi.spyOn(window, 'matchMedia').mockImplementation(
    (query) => Object.assign(new EventTarget(), { matches: false, media: query }) as MediaQueryList,
  );
});

afterEach(() => {
  vi.restoreAllMocks();
  history.replaceState(null, '', '/');
});

async function openSheet() {
  history.replaceState(null, '', '/app/');
  render(
    <BuiApp
      config={{
        appId: 'app',
        name: 'App',
        basePath: '/app/',
        apiBaseUrl: '/app/api',
        version: '1.0.0',
        theme: false,
        fetchFn,
      }}
    />,
  );
  await userEvent.click(await screen.findByRole('button', { name: 'New task' }));
  const header = (await screen.findByRole('heading', { name: 'A new task', level: 1 })).closest(
    'header',
  );
  const content = document.querySelector<HTMLElement>('[data-slot="sheet-content"]');
  if (!header || !content) throw new Error('no sheet');
  return { header, content };
}

it('a sheet pulled down by its header closes', async () => {
  const { header, content } = await openSheet();
  expect(content.dataset.state).toBe('open');
  Object.defineProperty(content, 'offsetHeight', { value: 400 });
  const at = (clientY: number) => {
    const touches = [{ clientX: 0, clientY }];
    return { touches, changedTouches: touches };
  };
  fireEvent.touchStart(header, at(100));
  fireEvent.touchMove(header, at(105));
  fireEvent.touchMove(header, at(450));
  fireEvent.touchEnd(header);
  await waitFor(() => {
    expect(content.isConnected).toBe(false);
  });
  expect(location.pathname).toBe('/app/');
});

it('Back closes a sheet too', async () => {
  const { content } = await openSheet();
  history.back();
  await waitFor(() => {
    expect(content.isConnected).toBe(false);
  });
  expect(location.pathname).toBe('/app/');
});
