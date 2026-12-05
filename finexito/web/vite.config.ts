import { readFileSync } from 'node:fs';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

const pkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as {
  version: string;
};

// A static build served by Caddy at https://ehsandar.dev/finexito/ (ADR-0019, ADR-0020): no server.
export default defineConfig({
  base: '/finexito/',
  appType: 'spa',
  plugins: [react(), tailwindcss()],
  define: { __FINEXITO_VERSION__: JSON.stringify(pkg.version) },
  // IPv4 loopback: the local gateway container reaches the host's 127.0.0.1, not ::1.
  server: { host: '127.0.0.1', port: 5174, strictPort: true },
  build: { target: 'es2023', sourcemap: true },
});
