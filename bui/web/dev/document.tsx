/**
 * The whole shell showing a document screen (`/document.html` in `pnpm dev`), for the print check
 * (`pnpm print-check`, scripts/print-check.mjs): the `screen.document` fixture as an app's page, with
 * navigation, a signed-in person and the toolbar, so printing shows whether only the document is left.
 * Every screen route answers the fixture; the theme and actions are refused.
 */
import '../src/styles.css';
import { createApp } from '../src/shell/app';
import { fixture } from '../src/testing/fixtures';

const shown = fixture('screen.document');
if (shown.kind !== 'screen') throw new Error('screen.document is not a screen');
const doc = shown.doc;

const json = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ETag: '"fixture"' },
  });

const fetchFn: typeof fetch = (input) => {
  const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
  if (url.includes('/v1/ui/screens/')) return Promise.resolve(json(doc));
  if (url.endsWith('/auth/session'))
    return Promise.resolve(
      json({ user: { id: 'u1', email: 'sam@example.com', name: 'Sam Reader', picture: null } }),
    );
  return Promise.resolve(json({ error: { code: 'not_found' } }, 404));
};

createApp({
  appId: 'site',
  name: 'Document',
  basePath: '/document.html',
  apiBaseUrl: '/api',
  home: '/cv',
  version: 'dev',
  theme: false,
  nav: [
    { label: 'Home', route: '/', icon: 'grid' },
    { label: 'CV', route: '/cv', icon: 'print' },
  ],
  fetchFn,
});
