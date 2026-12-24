/**
 * The CMS's web app (cms/docs/cms.md): the shared BUI shell (ADR-0020) showing the site's pages and the
 * blog. Every screen comes from the server (cms/server); editors find the admin screens at /cms/admin
 * (no nav item: the admin site's own look comes later).
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __CMS_VERSION__: string;

createApp({
  appId: 'cms',
  name: 'baldosa.app',
  icon: '/icons/app/blog.svg',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/c/api',
  version: __CMS_VERSION__,
  nav: [
    { label: 'Home', route: '/', icon: 'star' },
    { label: 'Blog', route: '/blog', icon: 'edit' },
  ],
});
