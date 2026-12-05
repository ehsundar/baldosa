import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vitest/config';

// The package has no build of its own: apps compile its sources. This config serves the dev gallery
// (`pnpm dev`: every conformance fixture, rendered) and runs the tests.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    // The gallery imports the fixtures from ../contracts.
    fs: { allow: ['.', '../contracts'] },
  },
  test: {
    environment: 'happy-dom',
    include: ['src/**/*.test.{ts,tsx}'],
    setupFiles: ['src/test-setup.ts'],
  },
});
