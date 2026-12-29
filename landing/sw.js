// The site's one service worker (landing/README.md): when a page cannot be reached, it shows /offline.html
// instead of the browser's error. It keeps nothing else, so nobody is ever served an old version of an app.
// Raise the number when the page, its icon or its font changes: they are fetched only when this file changes.
const CACHE = 'offline-1';
const PAGE = '/offline.html';

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(CACHE).then((cache) => cache.addAll([PAGE, '/icons/favicon.svg', '/fonts/inter.woff2'])),
  );
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  // Opening a page. Everything else, and signing in, goes to the network as if this were not here.
  if (request.mode === 'navigate' && !new URL(request.url).pathname.startsWith('/auth/')) {
    event.respondWith(fetch(request).catch(() => caches.match(PAGE)));
    return;
  }
  // The two files the offline page is made of.
  const { origin, pathname } = new URL(request.url);
  if (origin === self.location.origin && (pathname === '/icons/favicon.svg' || pathname === '/fonts/inter.woff2')) {
    event.respondWith(fetch(request).catch(() => caches.match(pathname)));
  }
});
