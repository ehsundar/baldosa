// Print check (`pnpm print-check` in bui/web, `just print-check`): prints a BUI document screen to PDF in
// headless Chrome and checks what comes out (bui/docs/server-driven-ui.md §4.1, ADR-0035).
//
//   pnpm print-check [--out DIR] [--if-chrome]
//
// Starts a Vite server for dev/document.tsx (the whole shell showing the `screen.document` fixture, with
// navigation, a signed-in person and a toolbar) and checks that:
//   - on screen, `look: paper` draws the document as an A4-wide sheet (210 mm) and <html> carries the marks;
//   - for print, nothing of the shell is visible, the page is white and the sheet has no shadow or padding;
//   - what prints is the document's text and nothing of the shell's;
//   - the PDF has one page, of A4 size;
//   - while printing, the title is the document's file name.
// --out writes document.pdf and print.png (the page as printed) there, to look at.
// Chrome: $CHROME_PATH, else the standard macOS / Linux install locations; without one it fails, or with
// --if-chrome (`just ci`) says it skipped.
/* global window, document, getComputedStyle */
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { chromium } from 'playwright-core';
import { createServer } from 'vite';

const { values } = parseArgs({
  options: { out: { type: 'string' }, 'if-chrome': { type: 'boolean', default: false } },
});

const candidates = [
  process.env.CHROME_PATH,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
].filter(Boolean);
const executablePath = candidates.find((p) => existsSync(p));
if (!executablePath) {
  console.error(
    `print-check: no Chrome found; set CHROME_PATH.${values['if-chrome'] ? ' Skipped.' : ''}`,
  );
  process.exit(values['if-chrome'] ? 0 : 1);
}

// A4 in PDF points (1/72 in).
const A4 = { width: 595.28, height: 841.89 };
const MM = 96 / 25.4; // CSS px per mm

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failures.push(what);
};

/** The page boxes of a PDF written by Chrome (Skia), whose page objects are plain (not in object
 * streams). Its text is in Type 3 system fonts, so what prints is checked in the page instead. */
function pageBoxes(bytes) {
  return [
    ...bytes
      .toString('latin1')
      .matchAll(/\/Type\s*\/Page\b(?!s)[\s\S]*?\/MediaBox\s*\[([^\]]+)\]/g),
  ].map((m) => m[1].trim().split(/\s+/).map(Number));
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const server = await createServer({ root, server: { port: 0 }, logLevel: 'error' });
await server.listen();
const address = server.httpServer?.address();
const port = typeof address === 'object' && address ? address.port : 0;

const browser = await chromium.launch({ executablePath, headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const errors = [];
  page.on('pageerror', (err) => errors.push(String(err)));
  await page.goto(`http://localhost:${port}/document.html`);
  await page.waitForSelector('[data-bui-sheet]', { timeout: 30_000 });
  await page.waitForSelector('[data-bui-chrome]');

  // On screen.
  const screen = await page.evaluate(() => {
    const sheet = document.querySelector('[data-bui-sheet]');
    const html = document.documentElement;
    return {
      document: html.dataset.buiDocument ?? null,
      look: html.dataset.buiLook ?? null,
      sheetWidth: sheet ? sheet.getBoundingClientRect().width : 0,
      chromeVisible: [...document.querySelectorAll('[data-bui-chrome]')].some(
        (el) => el.getBoundingClientRect().height > 0,
      ),
      text: document.body.innerText,
      printButton: !!document.querySelector('button[aria-label="Print"]'),
    };
  });
  check(
    screen.document === 'a4' && screen.look === 'paper',
    '<html> is marked as an A4 paper document',
  );
  check(
    Math.abs(screen.sheetWidth - 210 * MM) < 1,
    `the sheet is 210 mm wide on screen (${screen.sheetWidth.toFixed(1)} px)`,
  );
  check(
    screen.chromeVisible &&
      screen.printButton &&
      ['Document', 'Home', 'SR'].every((w) => screen.text.includes(w)),
    'the shell (name, navigation, the person, Print) is shown on screen',
  );

  // For print.
  await page.emulateMedia({ media: 'print' });
  const printed = await page.evaluate(() => {
    const sheet = document.querySelector('[data-bui-sheet]');
    const visible = (el) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden';
    };
    const s = sheet ? getComputedStyle(sheet) : null;
    return {
      chrome: [
        ...document.querySelectorAll('[data-bui-chrome], button[aria-label="Print"]'),
      ].filter(visible).length,
      background: getComputedStyle(document.body).backgroundColor,
      shadow: s?.boxShadow ?? '',
      padding: s?.paddingLeft ?? '',
      text: document.body.innerText,
    };
  });
  check(printed.chrome === 0, 'no part of the shell is visible when printing');
  check(
    /^rgb\(255, 255, 255\)$|^white$/.test(printed.background),
    `the page is white (${printed.background})`,
  );
  check(
    printed.shadow === 'none' && printed.padding === '0px',
    'the sheet has no shadow or padding when printing',
  );
  for (const words of ['Ana Pérez', 'Engineer · Lisbon', 'Staff engineer, Acme', '2021 – now'])
    check(printed.text.includes(words), `what prints shows “${words}”`);
  for (const words of ['Document', 'Home', 'SR'])
    check(!printed.text.includes(words), `what prints leaves out the shell's “${words}”`);
  if (values.out) {
    mkdirSync(values.out, { recursive: true });
    await page.screenshot({ path: join(values.out, 'print.png'), fullPage: true });
  }

  // The title while printing: beforeprint swaps it for the file name, afterprint puts it back.
  const titles = await page.evaluate(() => {
    const before = document.title;
    window.dispatchEvent(new Event('beforeprint'));
    const during = document.title;
    window.dispatchEvent(new Event('afterprint'));
    return { before, during, after: document.title };
  });
  check(
    titles.during === 'Ana Pérez – CV' && titles.after === titles.before,
    `the title is the file name while printing ("${titles.during}")`,
  );

  // The PDF, with the page size and margins from the stylesheet's @page.
  const pdf = await page.pdf({ preferCSSPageSize: true, printBackground: true });
  if (values.out) writeFileSync(join(values.out, 'document.pdf'), pdf);
  const boxes = pageBoxes(pdf);
  check(boxes.length === 1, `the PDF has one page (${boxes.length})`);
  const [, , w = 0, h = 0] = boxes[0] ?? [];
  check(
    Math.abs(w - A4.width) < 2 && Math.abs(h - A4.height) < 2,
    `the page is A4 (${w} × ${h} pt)`,
  );
  check(errors.length === 0, `no page errors${errors.length ? `: ${errors.join('; ')}` : ''}`);
} finally {
  await browser.close();
  await server.close();
}

if (failures.length) {
  console.error(`print-check: ${failures.length} failed.`);
  process.exit(1);
}
console.log('print-check: the document prints as one clean A4 page.');
