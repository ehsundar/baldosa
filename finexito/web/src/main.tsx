/**
 * Finexito's web app: the shared BUI shell (ADR-0020) with Finexito's name, path and nav. Every screen
 * comes from the server (finexito/server); nothing here knows about tasks.
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __FINEXITO_VERSION__: string;

createApp({
  appId: 'finexito',
  name: 'Finexito',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/finexito/api',
  version: __FINEXITO_VERSION__,
  // Messaging's inbox (messaging/docs/messaging.md §8): the bell, hidden where the gateway has no mount.
  inbox: true,
  nav: [
    { label: 'Inbox', route: '/todos', icon: 'inbox' },
    { label: 'New task', route: '/todos/add', icon: 'add', opens: 'sheet' },
    { label: 'Browse', route: '/todos/browse', icon: 'search' },
  ],
});
