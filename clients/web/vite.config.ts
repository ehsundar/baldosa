import { readFileSync } from 'node:fs';
import { defineConfig } from 'vitest/config';

const pkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as {
  version: string;
};

export default defineConfig({
  // SPA: the dev and preview servers answer deep links (`/@12,-4`) with index.html.
  appType: 'spa',
  // `Baldosa-Client: web/<version>` (docs/12-server-driven-ui.md §9).
  define: {
    __BALDOSA_VERSION__: JSON.stringify(pkg.version),
  },
  server: {
    port: 5173,
    strictPort: true,
    // The dev-only `/dev/gallery` imports the BUI fixtures from `contracts/`.
    fs: { allow: ['.', '../../contracts'] },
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
