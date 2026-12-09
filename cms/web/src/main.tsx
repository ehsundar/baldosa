/**
 * The CMS's web app (docs/18-cms.md): the shared BUI shell (ADR-0020) showing the site's pages and the
 * blog. Every screen comes from the server (cms/server); editors find the admin screens at /cms/admin
 * (no nav item: the admin site's own look comes later).
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __CMS_VERSION__: string;

createApp({
  appId: 'cms',
  name: 'ehsandar.dev',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/cms/api',
  version: __CMS_VERSION__,
  nav: [
    { label: 'Home', route: '/', icon: 'star' },
    { label: 'Blog', route: '/blog', icon: 'edit' },
  ],
});
