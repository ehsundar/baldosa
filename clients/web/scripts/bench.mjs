// Frame-time benchmark in headless Chrome against the fixture world (no server needed), or with
// `--live` against the running API and local CDN (`just api` + `just seed`).
//
//   pnpm bench [--size 256] [--frames 600] [--width 1440] [--height 900] [--dpr 2] [--screenshot out.png]
//
// Starts a Vite dev server, opens `/@0,0?fixture=SIZE&bench=FRAMES`, waits for the wall to load and
// prints the `baldosa bench` report (CPU + GPU time per frame along a scripted pan-and-zoom path).
// Chrome: $CHROME_PATH, else the standard macOS / Linux install locations.
/* global window, document */
import { existsSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { chromium } from 'playwright-core';
import { createServer } from 'vite';

const { values } = parseArgs({
  options: {
    size: { type: 'string', default: '256' },
    // --live: use the real API (/v1/config) and the local CDN (MinIO) instead of the fixture world.
    live: { type: 'boolean', default: false },
    frames: { type: 'string', default: '600' },
    width: { type: 'string', default: '1440' },
    height: { type: 'string', default: '900' },
    dpr: { type: 'string', default: '2' },
    path: { type: 'string', default: '/@0,0' },
    screenshot: { type: 'string' },
  },
});

const candidates = [
  process.env.CHROME_PATH,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
].filter(Boolean);
const executablePath = candidates.find((p) => existsSync(p));
if (!executablePath) {
  console.error('bench: no Chrome found; set CHROME_PATH.');
  process.exit(1);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
// Live mode must run on the dev origin (http://localhost:5173), the only origin the API allows via
// CORS; reuse a running `pnpm dev` if there is one. Fixture mode needs no API, so any port will do.
const LIVE_PORT = 5173;
const devRunning =
  values.live &&
  (await fetch(`http://localhost:${LIVE_PORT}/`).then(
    (r) => r.ok,
    () => false,
  ));
const server = devRunning
  ? null
  : await createServer({
      root,
      server: values.live ? { port: LIVE_PORT, strictPort: true } : { port: 0 },
      logLevel: 'error',
    });
await server?.listen();
const address = server?.httpServer?.address();
const port = typeof address === 'object' && address ? address.port : LIVE_PORT;
const url = `http://localhost:${port}${values.path}?${values.live ? '' : `fixture=${values.size}&`}bench=${values.frames}`;

const browser = await chromium.launch({
  executablePath,
  headless: true,
  args: ['--enable-gpu', '--ignore-gpu-blocklist', '--use-angle=metal'],
});
let exitCode = 0;
try {
  const page = await browser.newPage({
    viewport: { width: Number(values.width), height: Number(values.height) },
    deviceScaleFactor: Number(values.dpr),
  });
  const errors = [];
  page.on('pageerror', (err) => errors.push(String(err)));
  page.on('response', (res) => {
    if (res.status() >= 400 && !res.url().endsWith('/favicon.ico')) {
      errors.push(`${res.status()} ${res.url()}`);
    }
  });
  await page.goto(url);
  const renderer = await page.evaluate(() => {
    const gl = document.createElement('canvas').getContext('webgl2');
    const ext = gl?.getExtension('WEBGL_debug_renderer_info');
    return ext && gl ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) : 'unknown';
  });
  await page.waitForFunction(() => '__baldosaBench' in window, null, { timeout: 120_000 });
  const report = await page.evaluate(() => window.__baldosaBench);
  console.log(JSON.stringify({ url, renderer, ...report }, null, 2));
  if (values.screenshot) {
    await page.goto(url.replace(/&bench=\d+/, ''));
    await page.waitForTimeout(3000);
    await page.screenshot({ path: values.screenshot });
    console.log(`bench: screenshot written to ${values.screenshot}`);
  }
  if (errors.length > 0) {
    console.error('bench: page errors:\n' + errors.join('\n'));
    exitCode = 1;
  }
} finally {
  await browser.close();
  await server?.close();
}
process.exit(exitCode);
