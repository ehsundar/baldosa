/**
 * Scribe's web app: the shared BUI shell (ADR-0020) with Scribe's name, path and nav. Every screen comes from the
 * server (scribe/server).
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __SCRIBE_VERSION__: string;

createApp({
  appId: 'scribe',
  name: 'Scribe',
  icon: '/icons/app/scribe.svg',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/scribe/api',
  version: __SCRIBE_VERSION__,
  nav: [
    { label: 'Sessions', route: '/scribe', icon: 'history' },
    { label: 'Search', route: '/scribe/search', icon: 'search' },
  ],
});
