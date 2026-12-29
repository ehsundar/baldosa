import { render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { BuiApp } from './app';

it("the app's mark and name lead to all apps, on narrow and wide screens", async () => {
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
        fetchFn: () => Promise.resolve(new Response('{}', { status: 404 })),
      }}
    />,
  );
  const links = await screen.findAllByRole('link', { name: 'App, all apps' });
  expect(links.map((l) => l.getAttribute('href'))).toEqual(['/apps/', '/apps/']);
  history.replaceState(null, '', '/');
});
