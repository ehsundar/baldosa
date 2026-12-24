/**
 * mosaic's web app: the shared BUI shell (ADR-0020), where people pair and manage their devices. Every
 * screen comes from the server (mosaic/server).
 */
import { createApp } from '@ehsandar/bui';
import './main.css';

declare const __MOSAIC_VERSION__: string;

createApp({
  appId: 'mosaic',
  name: 'mosaic',
  icon: '/icons/app/devices.svg',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/mosaic/api',
  version: __MOSAIC_VERSION__,
  nav: [
    { label: 'Devices', route: '/devices', icon: 'grid' },
    { label: 'Add', route: '/devices/add', icon: 'add', opens: 'sheet' },
  ],
});
