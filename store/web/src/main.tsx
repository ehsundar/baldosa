/**
 * The store's web app (store/docs/store.md): the shared BUI shell (ADR-0020) with the store's name, path and
 * nav. Every screen comes from the server (store/server): the shop, orders, the wallet and the dev
 * payment page (/checkout/dev/{order}). Browsing is public; buying, orders and the wallet need sign-in.
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __STORE_VERSION__: string;

createApp({
  appId: 'store',
  name: 'Store',
  icon: '/icons/app/store.svg',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/store/api',
  version: __STORE_VERSION__,
  // Messaging's inbox (messaging/docs/messaging.md §8): the bell, hidden where the gateway has no mount.
  inbox: true,
  nav: [
    { label: 'Shop', route: '/', icon: 'tag' },
    { label: 'Orders', route: '/orders', icon: 'history' },
    { label: 'Wallet', route: '/wallet', icon: 'wallet' },
  ],
});
