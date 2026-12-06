/**
 * The CRM's web app (docs/18-crm.md): the shared BUI shell (ADR-0020) showing the site's pages and the
 * blog. Every screen comes from the server (crm/server); editors find the admin screens at /crm/admin
 * (no nav item: the admin site's own look comes later).
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __CRM_VERSION__: string;

createApp({
  appId: 'crm',
  name: 'ehsandar.dev',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/crm/api',
  version: __CRM_VERSION__,
  nav: [
    { label: 'Home', route: '/', icon: 'star' },
    { label: 'Blog', route: '/blog', icon: 'edit' },
  ],
});
