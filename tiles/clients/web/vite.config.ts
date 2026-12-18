import { readFileSync } from 'node:fs';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vitest/config';

const pkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as {
  version: string;
};

export default defineConfig({
  // The app's path on the platform origin (ADR-0017): https://ehsandar.dev/baldosa/. The gateway strips
  // it before nginx; the shell strips it before routing (src/base-path.ts).
  base: '/baldosa/',
  plugins: [react(), tailwindcss()],
  // SPA: the dev and preview servers answer deep links (`/baldosa/@12,-4`) with index.html.
  appType: 'spa',
  // `Baldosa-Client: web/<version>` (bui/docs/server-driven-ui.md §9).
  define: {
    __BALDOSA_VERSION__: JSON.stringify(pkg.version),
  },
  server: {
    // IPv4 loopback: the local gateway container reaches the host's 127.0.0.1, not ::1.
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    // The dev-only `/dev/gallery` imports the BUI fixtures from `bui/contracts/`.
    fs: { allow: ['.', '../../contracts', '../../../bui/contracts'] },
  },
  build: {
    target: 'es2023',
    sourcemap: true,
  },
  test: {
    environment: 'happy-dom',
    include: ['src/**/*.test.{ts,tsx}'],
    setupFiles: ['src/test-setup.ts'],
  },
});
