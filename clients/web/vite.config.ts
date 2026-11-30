import { defineConfig } from 'vitest/config';

export default defineConfig({
  // SPA: the dev and preview servers answer deep links (`/@12,-4`) with index.html.
  appType: 'spa',
  server: {
    port: 5173,
    strictPort: true,
  },
  build: {
    target: 'es2023',
    sourcemap: true,
  },
  test: {
    environment: 'happy-dom',
    include: ['src/**/*.test.ts'],
  },
});
