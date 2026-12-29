import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './shell/App';
import './main.css';

// Chrome may offer to install the app by itself, over the wall. The place for that is the apps page (landing/apps).
window.addEventListener('beforeinstallprompt', (e) => {
  e.preventDefault();
});

// The site's service worker, for its page without a connection (landing/README.md).
if (import.meta.env.PROD && 'serviceWorker' in navigator) {
  navigator.serviceWorker.register('/sw.js').catch(() => undefined);
}

const el = document.getElementById('app');
if (el) {
  createRoot(el).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
