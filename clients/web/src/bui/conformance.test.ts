/**
 * BUI conformance: renders every fixture in `contracts/bui-fixtures/index.json` and checks what its
 * description says a renderer must show or do (docs/12-server-driven-ui.md §14).
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FIXTURES, fixture } from '../dev/fixtures';
import { applyResult } from './actions';
import type { BuiForm } from './elements/inputs';
import type { BuiList } from './elements/layout';
import { formatCoins } from './format';
import type { IslandRenderer } from './host';
import {
  FakeHost,
  click,
  control,
  mountScreen,
  settle,
  textOf,
  type Mounted,
} from './test-harness';
import { DEFAULT_THEME } from './theme';
import {
  COMPONENT_TYPES,
  UPDATE_TO_SEE,
  UPDATE_TO_USE,
  isActionResult,
  isObject,
  isScreen,
  isTheme,
  type ActionResult,
  type Screen,
} from './types';
import { colourPickerIsland } from '../islands/colour-picker';
import { imageUploadIsland } from '../islands/image-upload';
import type { MediaApi } from '../islands/media/api';
import { signInIsland } from '../islands/sign-in';
import { tilePreviewIsland } from '../islands/tile-preview';
import type { AuthController } from '../shell/auth';

const screenOf = (name: string): Screen => fixture(name).doc as Screen;
const resultOf = (name: string): ActionResult => fixture(name).doc as ActionResult;

/** Strings a renderer must show for a component tree, following the §9 fallback rules. */
function expectedTexts(node: unknown, islands: ReadonlySet<string>): string[] {
  if (Array.isArray(node)) return node.flatMap((n) => expectedTexts(n, islands));
  if (!isObject(node) || typeof node.type !== 'string') return [];
  if (!COMPONENT_TYPES.has(node.type)) {
    return isObject(node.fallback) ? expectedTexts(node.fallback, islands) : [UPDATE_TO_SEE];
  }
  if (node.type === 'native') {
    return typeof node.island === 'string' && islands.has(node.island)
      ? []
      : expectedTexts(node.fallback, islands);
  }
  const s = (v: unknown): string[] => (typeof v === 'string' && v.trim() !== '' ? [v] : []);
  const out: string[] = [];
  switch (node.type) {
    case 'text':
    case 'badge':
      out.push(...s(node.text));
      break;
    case 'banner':
      out.push(...s(node.title), ...s(node.text));
      if (isObject(node.button)) out.push(...s(node.button.label));
      break;
    case 'button':
    case 'link':
      out.push(...s(node.label));
      break;
    case 'row':
      out.push(...s(node.title), ...s(node.subtitle));
      break;
    case 'section':
      out.push(...s(node.title), ...s(node.footer));
      break;
    case 'empty_state':
      out.push(...s(node.title), ...s(node.message));
      if (isObject(node.button)) out.push(...s(node.button.label));
      break;
    case 'text_field':
    case 'text_area':
    case 'toggle':
    case 'stepper':
      out.push(...s(node.label));
      break;
    case 'choice':
      out.push(...s(node.label));
      if (Array.isArray(node.options)) {
        for (const o of node.options) if (isObject(o)) out.push(...s(o.label));
      }
      break;
    case 'key_value':
      if (Array.isArray(node.items)) {
        for (const i of node.items) if (isObject(i)) out.push(...s(i.label));
      }
      break;
    case 'colour_swatch':
      out.push(...s(node.label ?? node.colour));
      break;
    case 'rich_text':
      if (Array.isArray(node.spans)) {
        out.push(
          node.spans
            .map((sp) => (isObject(sp) && typeof sp.text === 'string' ? sp.text : ''))
            .join(''),
        );
      }
      break;
    case 'list':
      if (Array.isArray(node.rows)) {
        for (const r of node.rows) if (isObject(r)) out.push(...s(r.title), ...s(r.subtitle));
        if (node.rows.length === 0 && typeof node.next !== 'string') {
          out.push(...expectedTexts(node.empty, islands));
        }
      }
      break;
  }
  for (const key of ['children', 'body', 'footer']) out.push(...expectedTexts(node[key], islands));
  return out;
}

const norm = (t: string): string => t.replace(/\s+/gu, ' ').trim();

let mounted: Mounted | null = null;

async function mount(
  name: string,
  opts: { host?: FakeHost; islands?: ReadonlyMap<string, IslandRenderer> } = {},
): Promise<Mounted> {
  mounted = await mountScreen(screenOf(name), opts);
  return mounted;
}

const fakeAuth = {
  signedIn: false,
  signInWithGoogle: vi.fn(),
  signInDev: vi.fn(() => Promise.resolve({ id: 'u1' })),
} as unknown as AuthController;

/** Media endpoints answering every image as ready (fixture media URLs use the `.test` domain). */
const fakeMedia: MediaApi = {
  createUpload: () => Promise.reject(new Error('not in conformance tests')),
  completeUpload: () => Promise.reject(new Error('not in conformance tests')),
  recrop: () => Promise.reject(new Error('not in conformance tests')),
  image: (id) =>
    Promise.resolve({
      id,
      status: 'ready',
      failureReason: null,
      accent: id.endsWith('101') ? '#2F9E44' : '#1971C2',
      urls: new Map([[256, `https://cdn.baldosa.test/i/${id}/256.webp`]]),
    }),
};

function implementedIslands(): Map<string, IslandRenderer> {
  return new Map<string, IslandRenderer>([
    ['sign_in', signInIsland({ auth: fakeAuth, googleClientId: null, devAuth: true })],
    ['tile_preview', tilePreviewIsland],
    [
      'image_upload',
      imageUploadIsland({
        media: fakeMedia,
        put: () => Promise.reject(new Error('not in conformance tests')),
        cdnBaseUrl: 'https://cdn.baldosa.test',
        variantSizes: [64, 256, 1024],
        maxSidePx: 12000,
        maxMegapixels: 60,
      }),
    ],
    ['colour_picker', colourPickerIsland],
  ]);
}

beforeEach(() => {
  vi.spyOn(console, 'warn').mockImplementation(() => undefined);
});

afterEach(() => {
  mounted?.el.remove();
  mounted = null;
  document.body.innerHTML = '';
  vi.restoreAllMocks();
});

describe('fixture index', () => {
  it('lists every fixture with a document', () => {
    expect(FIXTURES.length).toBeGreaterThanOrEqual(70);
    for (const f of FIXTURES) expect(f.doc, f.name).toBeDefined();
  });

  it('covers every component type', () => {
    const seen = new Set<string>();
    const walk = (n: unknown): void => {
      if (Array.isArray(n)) {
        n.forEach(walk);
        return;
      }
      if (!isObject(n)) return;
      if (typeof n.type === 'string') seen.add(n.type);
      Object.values(n).forEach(walk);
    };
    FIXTURES.forEach((f) => {
      walk(f.doc);
    });
    for (const t of COMPONENT_TYPES) expect(seen.has(t), t).toBe(true);
  });
});

describe('every screen fixture renders its content', () => {
  for (const f of FIXTURES.filter((x) => x.kind === 'screen')) {
    for (const withIslands of [false, true]) {
      it(`${f.name}${withIslands ? ' (with islands)' : ''}`, async () => {
        const islands = withIslands ? implementedIslands() : new Map<string, IslandRenderer>();
        const { root } = await mount(f.name, { islands });
        expect(isScreen(f.doc)).toBe(true);
        const screen = f.doc as Screen;
        const text = norm(textOf(root));
        if (typeof screen.title === 'string') {
          expect(norm(textOf(root.querySelector('h1') ?? root))).toBe(norm(screen.title));
        }
        const names = new Set(islands.keys());
        for (const expected of expectedTexts(
          [...(screen.body ?? []), ...(screen.footer ?? [])],
          names,
        )) {
          // Inline nodes (spans, links) may be separated by template whitespace.
          const squash = (t: string): string => t.replace(/\s+/gu, '');
          expect(squash(text), `${f.name}: "${expected}"`).toContain(squash(expected));
        }
        // Conforming documents never need the "update the app" placeholder.
        if (f.conforms) expect(text).not.toContain(UPDATE_TO_SEE);
      });
    }
  }
});

describe('layout', () => {
  it('component.vstack: spacing and alignment', async () => {
    const { root } = await mount('component.vstack');
    const stacks = [...root.querySelectorAll('.stack.v')];
    const classes = stacks.map((s) => s.className);
    expect(classes.some((c) => c.includes('gap-none'))).toBe(true);
    expect(classes.some((c) => c.includes('gap-m'))).toBe(true);
    expect(classes.some((c) => c.includes('gap-xl'))).toBe(true);
    expect(classes.some((c) => c.includes('align-centre'))).toBe(true);
  });

  it('component.hstack: avatar, name and badge in a row; end-aligned buttons', async () => {
    const { root } = await mount('component.hstack');
    const rows = [...root.querySelectorAll('.stack.h')];
    expect(rows[0]?.querySelector('bui-avatar')).not.toBeNull();
    expect(rows[0]?.querySelector('bui-badge')).not.toBeNull();
    expect(
      rows.some(
        (r) => r.classList.contains('align-end') && r.querySelectorAll('bui-button').length === 2,
      ),
    ).toBe(true);
  });

  it('component.section: titled group with footer, then an untitled one', async () => {
    const { root } = await mount('component.section');
    const sections = [...root.querySelectorAll('section')];
    expect(sections[0]?.querySelector('h2')?.textContent).toBe('Listing');
    expect(sections[0]?.getAttribute('aria-labelledby')).toBe(sections[0]?.querySelector('h2')?.id);
    expect(textOf(sections[0]?.querySelector('.section-footer') ?? root)).toBe(
      'Shown on the tile sheet.',
    );
    expect(sections[1]?.querySelector('h2')).toBeNull();
    expect(sections[1]?.querySelector('bui-row')).not.toBeNull();
  });

  it('component.list: rows with leading visuals, signed coins, badge and a navigating row', async () => {
    const { root, host } = await mount('component.list');
    const items = root.querySelectorAll('ul.list > li');
    expect(items).toHaveLength(3);
    expect(textOf(items[0] ?? root)).toContain('+300 ¢');
    expect(items[0]?.querySelector('svg.icon')).not.toBeNull();
    expect(items[1]?.querySelector('img')?.getAttribute('alt')).toBe('Bakery tile');
    expect(items[1]?.querySelector('.badge.tone-positive')?.textContent).toBe('Active');
    const nav = items[2]?.querySelector('button');
    expect(nav?.querySelector('.row-mark')).not.toBeNull();
    nav?.click();
    await settle(document.body);
    expect(host.called('navigate')[0]?.args).toEqual(['/tile/3/-4', null]);
  });

  it('component.row: subtitle, trailing text, avatar initials, external mark, explicit label', async () => {
    const { root, host } = await mount('component.row');
    expect(textOf(root)).toContain('24 Dec');
    expect(root.querySelector('.avatar')?.textContent.trim()).toBe('AP');
    const external = control(root, 'Ana Pérez');
    expect(external.querySelector('.row-mark[title]')).not.toBeNull();
    external.click();
    await settle(document.body);
    expect(host.called('confirm')).toHaveLength(1);
    expect(host.called('openUrl')[0]?.args).toEqual(['https://example.org/']);
    expect(root.querySelector('[aria-label="Sessions: 3 active"]')).not.toBeNull();
  });

  it('component.spacer and component.divider', async () => {
    const a = await mount('component.spacer');
    expect(a.root.querySelector('.stack.h bui-spacer')).not.toBeNull();
    a.el.remove();
    const b = await mount('component.divider');
    expect(b.root.querySelector('hr.separator')).not.toBeNull();
  });

  it('component.card: a plain card and a tappable one with button semantics', async () => {
    const { root, host } = await mount('component.card');
    const cards = root.querySelectorAll('article.card');
    expect(cards).toHaveLength(2);
    const tappable = root.querySelector<HTMLElement>('article[role="button"]');
    expect(tappable?.tabIndex).toBe(0);
    tappable?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await settle(document.body);
    expect(host.called('navigate')[0]?.args[0]).toBe('/wallet');
  });
});

describe('content', () => {
  it('component.text: one class per style and tone; headings for title and headline', async () => {
    const { root } = await mount('component.text');
    for (const s of ['title', 'headline', 'body', 'callout', 'caption', 'mono']) {
      expect(root.querySelector(`.style-${s}`), s).not.toBeNull();
    }
    for (const t of ['secondary', 'positive', 'warning', 'danger']) {
      expect(root.querySelector(`.tone-${t}`), t).not.toBeNull();
    }
    expect(root.querySelector('.style-title')?.getAttribute('role')).toBe('heading');
  });

  it('component.rich_text: structured spans, links, markup shown literally', async () => {
    const { root, host } = await mount('component.rich_text');
    expect(root.querySelector('strong')?.textContent).toBe('rules');
    const privacy = root.querySelector<HTMLAnchorElement>('a em')?.closest('a');
    expect(privacy?.getAttribute('href')).toBe('https://example.org/privacy');
    expect(root.querySelector('b')).toBeNull();
    expect(textOf(root)).toContain('Literal <b>tags</b> and **stars**.');
    privacy?.click();
    await settle(document.body);
    expect(host.called('confirm')).toHaveLength(1);
    expect(host.called('openUrl')[0]?.args[0]).toBe('https://example.org/privacy');
    await click(root, 'Contact us');
    expect(host.called('navigate')[0]?.args[0]).toBe('/me');
  });

  it('component.image: aspects, placeholder colour, decorative image hidden', async () => {
    const { root } = await mount('component.image');
    const frames = [...root.querySelectorAll<HTMLElement>('.image')];
    expect(frames.map((f) => f.className)).toEqual([
      'image aspect-square',
      'image aspect-wide',
      'image aspect-original',
    ]);
    expect(frames[0]?.style.backgroundColor).not.toBe('');
    const imgs = root.querySelectorAll('img');
    expect(imgs[0]?.getAttribute('alt')).toBe('Bakery storefront');
    expect(imgs[2]?.getAttribute('alt')).toBe('');
    expect(imgs[2]?.getAttribute('aria-hidden')).toBe('true');
  });

  it('component.badge: one per tone', async () => {
    const { root } = await mount('component.badge');
    for (const t of ['neutral', 'info', 'positive', 'warning', 'danger']) {
      expect(root.querySelector(`.badge.tone-${t}`), t).not.toBeNull();
    }
  });

  it('component.avatar: three sizes of initials, then a picture', async () => {
    const { root } = await mount('component.avatar');
    const avatars = [...root.querySelectorAll('.avatar')];
    expect(avatars.map((a) => a.classList[1])).toEqual(['small', 'medium', 'large', 'medium']);
    expect(avatars[0]?.textContent.trim()).toBe('AP');
    expect(avatars[0]?.getAttribute('role')).toBe('img');
    expect(avatars[3]?.querySelector('img')).not.toBeNull();
  });

  it('component.key_value: typed values formatted natively', async () => {
    const { root } = await mount('component.key_value');
    const text = textOf(root);
    expect(text).toContain('Ana Pérez');
    expect(text).toMatch(/12[,.\u202f\u00a0]?345/u);
    expect(text).toContain('300 ¢');
    expect(root.querySelectorAll('time')).toHaveLength(3);
    expect(root.querySelector('time')?.getAttribute('datetime')).toBe('2026-12-24T00:00:00Z');
    expect(text).toContain('#E8590C');
    expect(root.querySelector('.kv .swatch')).not.toBeNull();
  });

  it('component.coin_amount: theme symbol, signs and accessible names', async () => {
    const { root } = await mount('component.coin_amount');
    const text = textOf(root);
    for (const s of ['1,250 ¢', '+300 ¢', '−120 ¢', '0 ¢']) expect(text).toContain(s);
    const spoken = [...root.querySelectorAll('.sr-only')].map((e) => e.textContent);
    expect(spoken).toContain('plus 300 coins');
    expect(spoken).toContain('minus 120 coins');
    expect(root.querySelector('.tone-danger')).not.toBeNull();
  });

  it('component.colour_swatch: label, else the hex code', async () => {
    const { root } = await mount('component.colour_swatch');
    expect(textOf(root)).toContain('Accent');
    expect(textOf(root)).toContain('#1C7ED6');
    expect(root.querySelectorAll('.swatch')).toHaveLength(2);
  });

  it('component.empty_state: icon, title, message and a primary button', async () => {
    const { root, host } = await mount('component.empty_state');
    expect(root.querySelector('.empty-icon svg')).not.toBeNull();
    expect(control(root, 'Redeem a voucher').dataset.style).toBe('primary');
    await click(root, 'Redeem a voucher');
    expect(host.called('navigate')[0]?.args[0]).toBe('/wallet/redeem');
  });

  it('component.banner: four tones, a title and a button', async () => {
    const { root } = await mount('component.banner');
    for (const t of ['neutral', 'info', 'warning', 'danger']) {
      expect(root.querySelector(`.alert.tone-${t}`), t).not.toBeNull();
    }
    expect(root.querySelector('.alert.tone-info .alert-title')).not.toBeNull();
    expect(root.querySelector('.alert.tone-warning bui-button')).not.toBeNull();
    expect(root.querySelector('.alert.tone-danger')?.getAttribute('role')).toBe('alert');
  });
});

describe('inputs and forms', () => {
  it('component.text_field: keyboards, capitalisation, help and prefilled value', async () => {
    const { root } = await mount('component.text_field');
    const inputs = [...root.querySelectorAll('input')];
    expect(inputs.map((i) => i.type)).toEqual(['text', 'email', 'url', 'text', 'text']);
    expect(inputs[0]?.value).not.toBe('');
    expect(inputs[0]?.getAttribute('aria-required')).toBe('true');
    expect(inputs[0]?.getAttribute('aria-describedby')).toBeTruthy();
    expect(inputs[1]?.getAttribute('autocapitalize')).toBe('none');
    expect(inputs[2]?.getAttribute('placeholder')).toBeTruthy();
    expect(inputs[3]?.getAttribute('inputmode')).toBe('numeric');
    expect(inputs[4]?.getAttribute('autocapitalize')).toBe('characters');
    // Every input has a label.
    for (const i of inputs) expect(root.querySelector(`label[for="${i.id}"]`)).not.toBeNull();
  });

  it('component.text_area: line hint', async () => {
    const { root } = await mount('component.text_area');
    const areas = root.querySelectorAll('textarea');
    expect(areas[0]?.getAttribute('rows')).toBe('6');
    expect(areas[1]?.getAttribute('autocapitalize')).toBe('words');
  });

  it('component.choice: segmented (30 selected), list with details, menu', async () => {
    const { root } = await mount('component.choice');
    const seg = root.querySelector('.choice.segmented');
    expect(seg?.querySelector<HTMLInputElement>('input[value="30"]')?.checked).toBe(true);
    const list = root.querySelector('.choice.list');
    expect(
      [...(list?.querySelectorAll<HTMLInputElement>('input') ?? [])].some((i) => i.checked),
    ).toBe(false);
    expect(list?.querySelector('.option-detail')).not.toBeNull();
    expect(root.querySelector('select')).not.toBeNull();
    expect(root.querySelectorAll('[role="radiogroup"]')).toHaveLength(2);
  });

  it('component.toggle: switches on and off', async () => {
    const { root } = await mount('component.toggle');
    const sw = [...root.querySelectorAll<HTMLInputElement>('input[role="switch"]')];
    expect(sw.map((s) => s.checked)).toEqual([true, false]);
  });

  it('component.stepper: values, steps and limits', async () => {
    const { root } = await mount('component.stepper');
    const inputs = [...root.querySelectorAll<HTMLInputElement>('input[type="number"]')];
    expect(inputs.map((i) => i.value)).toEqual(['30', '10']);
    await click(root, 'Increase Copies');
    expect(root.querySelectorAll<HTMLInputElement>('input[type="number"]')[1]?.value).toBe('15');
    const form = root.querySelector<BuiForm>('bui-form');
    expect(form?.values()).toMatchObject({ copies: 15 });
  });

  it('component.hidden: only Save is visible; submitting sends the hidden values', async () => {
    const { root, host } = await mount('component.hidden');
    expect(root.querySelectorAll('input')).toHaveLength(0);
    await click(root, 'Save');
    const post = host.called('postAction')[0];
    expect(post?.args[0]).toBe('listing.save');
    expect(post?.args[1]).toEqual({ rental_id: 'r-1', x: 3, agree: true, tags: ['a', 'b'] });
  });

  it('component.form: Return submits form.submit with an idempotency key', async () => {
    const { root, host } = await mount('component.form');
    const input = root.querySelector('input');
    input?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await settle(document.body);
    const post = host.called('postAction')[0];
    expect(post?.args[0]).toBe('profile.update');
    expect(post?.args[1]).toEqual({ display_name: 'Ana' });
    expect(post?.args[2]).toMatch(/^[0-9a-f-]{36}$/u);
  });
});

describe('interactive', () => {
  it('component.button: styles, icon, accessible label, confirmation', async () => {
    const { root, host } = await mount('component.button');
    const buttons = [...root.querySelectorAll('button.btn')];
    for (const s of ['primary', 'secondary', 'destructive', 'plain']) {
      expect(
        buttons.some((b) => (b as HTMLElement).dataset.style === s),
        s,
      ).toBe(true);
    }
    expect(buttons.some((b) => b.querySelector('svg.icon'))).toBe(true);
    expect(buttons.some((b) => b.hasAttribute('aria-label'))).toBe(true);
    host.confirmAnswer = false;
    const confirming = buttons.at(-1) as HTMLButtonElement;
    confirming.click();
    await settle(document.body);
    const confirm = host.called('confirm')[0]?.args[0] as {
      destructive?: boolean;
      cancel_label: string;
    };
    expect(confirm.destructive).toBe(true);
    expect(confirm.cancel_label).toBe('Cancel');
    // Cancelled: the action did not run.
    expect(host.calls.filter((c) => c.method !== 'confirm')).toHaveLength(0);
  });

  it('component.icon_button: toolbar icons with accessible names; confirmation in the body', async () => {
    const { root, host } = await mount('component.icon_button');
    const toolbar = root.querySelector('[role="toolbar"]');
    const names = [...(toolbar?.querySelectorAll('button') ?? [])].map((b) =>
      b.getAttribute('aria-label'),
    );
    expect(names).toEqual(['Share', 'Close']);
    const del = root.querySelector<HTMLButtonElement>('.body button.btn-ghost');
    del?.click();
    await settle(document.body);
    expect(host.called('confirm')).toHaveLength(1);
  });

  it('component.link: external link asks first; internal link navigates', async () => {
    const { root, host } = await mount('component.link');
    await click(root, 'Terms');
    expect(host.called('confirm')).toHaveLength(1);
    expect(host.called('openUrl')[0]?.args[0]).toBe('https://example.org/terms');
    await click(root, 'Your profile');
    expect(host.called('navigate')[0]?.args[0]).toBe('/me');
  });
});

describe('islands', () => {
  const names = ['tile_preview', 'image_upload', 'colour_picker', 'sign_in', 'grid_locator'];
  for (const island of names) {
    it(`island.${island}: fallback without the island`, async () => {
      const { root } = await mount(`island.${island}`);
      expect(root.querySelector('bui-native')).toBeNull();
      const doc = screenOf(`island.${island}`);
      for (const t of expectedTexts(doc.body, new Set())) expect(textOf(root)).toContain(norm(t));
    });
  }

  it('island.tile_preview: drawn like the wall (accent under the picture)', async () => {
    const { root } = await mount('island.tile_preview', { islands: implementedIslands() });
    const preview = root.querySelector<HTMLElement>('.tile-preview');
    expect(preview?.getAttribute('role')).toBe('img');
    expect(preview?.style.backgroundColor).not.toBe('');
    expect(preview?.querySelector('img')).not.toBeNull();
  });

  it('island.image_upload: the native ordered list, first marked as the tile; submits ids in order', async () => {
    const { root, host } = await mount('island.image_upload', { islands: implementedIslands() });
    expect(root.querySelector('baldosa-image-upload')).not.toBeNull();
    // The real island, not the fallback.
    expect(textOf(root)).not.toContain('Update the app to change the pictures.');
    const items = [...root.querySelectorAll('.iu-item')];
    expect(items).toHaveLength(2);
    expect(textOf(items[0] ?? root)).toContain('Tile');
    expect(textOf(items[1] ?? root)).not.toContain('Tile');
    expect(textOf(root)).toContain('2 of 10');
    expect(textOf(root)).toContain('JPEG, PNG or WebP, up to 25 MB each, at least 256 px');
    const imgs = [...root.querySelectorAll<HTMLImageElement>('.iu-thumb img')];
    expect(imgs.map((i) => i.getAttribute('src'))).toEqual([
      'https://cdn.baldosa.test/i/00000000-0000-7000-8000-000000000101/256.webp',
      'https://cdn.baldosa.test/i/00000000-0000-7000-8000-000000000102/256.webp',
    ]);
    const ids = ['00000000-0000-7000-8000-000000000101', '00000000-0000-7000-8000-000000000102'];
    expect(root.querySelector<BuiForm>('bui-form')?.values()).toEqual({ image_ids: ids });
    // Reorder with the keyboard-accessible buttons: the second picture becomes the tile.
    await click(root, 'Move picture 2 earlier');
    expect(root.querySelector<BuiForm>('bui-form')?.values()).toEqual({
      image_ids: [...ids].reverse(),
    });
    expect(root.querySelector('baldosa-image-upload [aria-live]')?.textContent).toContain(
      'It is now the tile.',
    );
    await click(root, 'Save');
    expect(host.called('postAction')[0]?.args.slice(0, 2)).toEqual([
      'listing.save',
      { image_ids: [...ids].reverse() },
    ]);
  });

  it('island.colour_picker: shows #E8590C and writes #RRGGBB to accent_color', async () => {
    const { root } = await mount('island.colour_picker', { islands: implementedIslands() });
    expect(root.querySelector('baldosa-colour-picker')).not.toBeNull();
    expect(textOf(root)).toContain('Accent colour');
    const hex = root.querySelector<HTMLInputElement>('input.cp-hex');
    expect(hex?.value).toBe('#E8590C');
    const form = root.querySelector<BuiForm>('bui-form');
    expect(form?.values()).toEqual({ accent_color: '#E8590C' });
    if (!hex) throw new Error('no hex input');
    hex.value = '1a2b3c';
    hex.dispatchEvent(new Event('input', { bubbles: true }));
    await settle(document.body);
    expect(form?.values()).toEqual({ accent_color: '#1A2B3C' });
    hex.value = 'nope';
    hex.dispatchEvent(new Event('input', { bubbles: true }));
    await settle(document.body);
    expect(form?.validate()).toBe(false);
    await settle(document.body);
    expect(textOf(root)).toContain('Use a colour like #1A2B3C.');
  });

  it('island.sign_in: dev sign-in posts, then runs `then` (navigate /me)', async () => {
    const { root, host } = await mount('island.sign_in', { islands: implementedIslands() });
    const form = root.querySelector<HTMLFormElement>('form.dev-sign-in');
    expect(form).not.toBeNull();
    const email = form?.querySelector<HTMLInputElement>('input[name="email"]');
    if (email) email.value = 'ana@baldosa.test';
    form?.dispatchEvent(new Event('submit', { cancelable: true, bubbles: true }));
    await settle(document.body);
    await new Promise((r) => setTimeout(r, 0));
    await settle(document.body);
    expect(fakeAuth.signInDev).toHaveBeenCalledWith('ana@baldosa.test', '');
    expect(host.called('navigate')[0]?.args[0]).toBe('/me');
  });

  it('island.grid_locator: fallback button focuses the grid', async () => {
    const { root, host } = await mount('island.grid_locator', { islands: implementedIslands() });
    await click(root, 'Show on the grid');
    expect(host.called('gridFocus')[0]?.args.slice(0, 2)).toEqual([3, -4]);
  });
});

describe('actions', () => {
  it('action.navigate: own presentation, and an override', async () => {
    const { root, host } = await mount('action.navigate');
    await click(root, 'Open wallet');
    await click(root, 'Edit as sheet');
    expect(host.called('navigate').map((c) => c.args)).toEqual([
      ['/wallet', null],
      [expect.any(String), 'sheet'],
    ]);
  });

  it('action.dismiss', async () => {
    const { root, host } = await mount('action.dismiss');
    root.querySelector<HTMLButtonElement>('.body button')?.click();
    await settle(document.body);
    expect(host.called('dismiss').length).toBeGreaterThan(0);
  });

  it('action.submit: client rules first, then POST with key; footer submits by id with extra', async () => {
    const { root, host } = await mount('action.submit');
    await click(root, 'Redeem');
    expect(host.called('postAction')).toHaveLength(0);
    expect(textOf(root)).toContain('Voucher code is required.');
    const input = root.querySelector<HTMLInputElement>('input');
    expect(input?.getAttribute('aria-invalid')).toBe('true');
    if (!input) throw new Error('no input');
    input.value = 'abc';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await click(root, 'Redeem');
    expect(textOf(root)).toContain('Voucher code must be at least 4 characters.');
    input.value = 'ABCD';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    let open: () => void = () => undefined;
    host.gate = new Promise<void>((r) => {
      open = r;
    });
    const button = root.querySelector<HTMLButtonElement>('.body bui-button button');
    if (!button) throw new Error('no button');
    button.click();
    await settle(document.body);
    // In flight: disabled with progress.
    expect(button.disabled).toBe(true);
    expect(button.querySelector('.spinner')).not.toBeNull();
    open();
    host.gate = null;
    await settle(document.body);
    expect(button.disabled).toBe(false);
    const first = host.called('postAction')[0];
    expect(first?.args.slice(0, 2)).toEqual(['voucher.redeem', { code: 'ABCD' }]);
    await click(root, 'Redeem (footer)');
    const second = host.called('postAction')[1];
    expect(second?.args.slice(0, 2)).toEqual([
      'voucher.redeem',
      { code: 'ABCD', source: 'footer' },
    ]);
    expect(second?.args[2]).not.toBe(first?.args[2]);
  });

  it('action.submit: a lost response keeps the idempotency key for the retry', async () => {
    const { root, host } = await mount('action.submit');
    const input = root.querySelector<HTMLInputElement>('input');
    if (!input) throw new Error('no input');
    input.value = 'ABCD';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    host.postError = new TypeError('offline');
    await click(root, 'Redeem (footer)');
    expect(textOf(root)).toContain('Check your connection');
    host.postError = null;
    await click(root, 'Redeem (footer)');
    const [a, b] = host.called('postAction');
    expect(a?.args[2]).toBe(b?.args[2]);
  });

  it('action.call: POST params without a form', async () => {
    const { root, host } = await mount('action.call');
    await click(root, 'Rent for 30 days');
    const post = host.called('postAction')[0];
    expect(post?.args.slice(0, 2)).toEqual(['rental.create', { x: 3, y: -4, days: 30 }]);
    expect(post?.args[2]).toMatch(/^[0-9a-f-]{36}$/u);
  });

  it('action.open_url: untrusted asks; trusted, mailto and tel do not', async () => {
    const { root, host } = await mount('action.open_url');
    for (const label of ['Visit website', 'Help', 'Email', 'Call']) await click(root, label);
    expect(host.called('confirm')).toHaveLength(1);
    expect(host.called('openUrl').map((c) => c.args[0])).toEqual([
      'https://example.org/bakery',
      'https://baldosa.test/help',
      'mailto:hello@example.org',
      'tel:+34600000000',
    ]);
  });

  it('action.share, action.copy, action.refresh', async () => {
    const share = await mount('action.share');
    await click(share.root, 'Share');
    expect(share.host.called('share')[0]?.args[0]).toMatch(/^https:/u);
    share.el.remove();
    const copy = await mount('action.copy');
    await click(copy.root, 'Copy code');
    expect(copy.host.called('copy')[0]?.args).toEqual(['WELCOME-2026']);
    expect(copy.host.called('toast')[0]?.args[0]).toMatchObject({ text: 'Code copied' });
    copy.el.remove();
    const refresh = await mount('action.refresh');
    await click(refresh.root, 'Refresh');
    expect(refresh.host.called('invalidate')[0]?.args[0]).toEqual(['wallet', 'tile:3:-4']);
  });

  it('action.grid_focus: keep zoom, overview, close', async () => {
    const { root, host } = await mount('action.grid_focus');
    for (const b of root.querySelectorAll<HTMLButtonElement>('.body button')) b.click();
    await settle(document.body);
    expect(host.called('gridFocus').map((c) => c.args)).toEqual([
      [3, -4, null],
      [3, -4, 'overview'],
      [3, -4, 'close'],
    ]);
  });

  it('action.sign_in: with and without a follow-up', async () => {
    const { root, host } = await mount('action.sign_in');
    for (const b of root.querySelectorAll<HTMLButtonElement>('.body button')) b.click();
    await settle(document.body);
    expect(host.called('signIn').map((c) => c.args[0])).toEqual([
      { type: 'navigate', route: '/rent/3/-4' },
      null,
    ]);
  });

  it('action.sign_out: confirms, then signs out', async () => {
    const { root, host } = await mount('action.sign_out');
    await click(root, 'Sign out');
    expect(host.calls.map((c) => c.method)).toEqual(['confirm', 'signOut']);
  });
});

describe('action results', () => {
  /** A screen with a form holding `title` and `link_url`, as the result fixtures assume. */
  async function scope(): Promise<Mounted> {
    mounted = await mountScreen({
      bui: '1.0',
      id: 't',
      route: '/t',
      presentation: 'push',
      title: 'T',
      body: [
        {
          type: 'form',
          id: 'f',
          children: [
            { type: 'text_field', name: 'title', label: 'Title', value: 'x' },
            { type: 'text_field', name: 'link_url', label: 'Link' },
          ],
        },
      ],
    });
    return mounted;
  }

  async function apply(name: string): Promise<Mounted> {
    const m = await scope();
    const form = m.root.querySelector<BuiForm>('bui-form');
    const doc = fixture(name).doc;
    expect(isActionResult(doc)).toBe(true);
    await applyResult(doc as ActionResult, { host: m.host, scope: m.el, form, source: {} });
    await settle(document.body);
    return m;
  }

  it('result.ok: toast, published, invalidate, then replace-navigate', async () => {
    const { host } = await apply('result.ok');
    expect(host.calls.map((c) => c.method)).toEqual([
      'toast',
      'published',
      'invalidate',
      'navigate',
    ]);
    expect(host.called('published')[0]?.args[0]).toEqual({ 'chunk:0,-1': 43 });
    expect(host.called('invalidate')[0]?.args[0]).toEqual(['tile:3:-4', 'chunk:0:-1', 'wallet']);
    expect(host.called('navigate')[0]?.args).toEqual(['/listing/edit?rental=r-1', 'replace']);
  });

  it('result.ok_minimal: nothing happens', async () => {
    const { host } = await apply('result.ok_minimal');
    expect(host.calls).toHaveLength(0);
  });

  it('result.ok_dismiss: neutral toast, refresh me, dismiss', async () => {
    const { host } = await apply('result.ok_dismiss');
    expect(host.calls.map((c) => c.method)).toEqual(['toast', 'invalidate', 'dismiss']);
    expect(host.called('invalidate')[0]?.args[0]).toEqual(['me']);
  });

  it('result.invalid: inline errors, banner in the form, focus on the first field', async () => {
    const { root, host } = await apply('result.invalid');
    await new Promise((r) => setTimeout(r, 0));
    const text = textOf(root);
    expect(text).toContain('Title must be 80 characters or fewer.');
    expect(text).toContain('Links must start with https://.');
    expect(root.querySelector('.form-banner')?.textContent).toContain(
      'Please fix the highlighted fields.',
    );
    const title = root.querySelector<HTMLInputElement>('input[name="title"]');
    expect(title?.value).toBe('x');
    expect(title?.getAttribute('aria-invalid')).toBe('true');
    expect(root.activeElement).toBe(title);
    expect(host.calls).toHaveLength(0);
  });

  it('result.invalid: errors for names not on screen go to the banner', async () => {
    const m = await mountScreen({
      bui: '1.0',
      id: 't',
      route: '/t',
      presentation: 'push',
      body: [],
    });
    mounted = m;
    await applyResult(resultOf('result.invalid'), {
      host: m.host,
      scope: m.el,
      form: null,
      source: {},
    });
    await settle(document.body);
    const banner = textOf(m.root.querySelector('.banner') ?? m.root);
    expect(banner).toContain('Please fix the highlighted fields.');
    expect(banner).toContain('Title must be 80 characters or fewer.');
  });

  it('result.error: banner with a button, screen kept, wallet refreshed', async () => {
    const { root, host } = await apply('result.error');
    expect(textOf(root)).toContain('You need 300 coins; you have 120.');
    expect(root.querySelector<HTMLInputElement>('input[name="title"]')?.value).toBe('x');
    expect(host.called('invalidate')[0]?.args[0]).toEqual(['wallet']);
    await click(root, 'Open wallet');
    expect(host.called('navigate')[0]?.args[0]).toBe('/wallet');
  });

  it('result.error_then: banner, refresh, close the sheet', async () => {
    const { root, host } = await apply('result.error_then');
    expect(textOf(root)).toContain('Someone rented this tile a moment ago.');
    expect(host.calls.map((c) => c.method)).toEqual(['invalidate', 'dismiss']);
  });

  it('result.replace: swaps the screen in place and shows the toast', async () => {
    const { host, el } = await apply('result.replace');
    const replace = host.called('replace')[0];
    expect(replace?.args[0]).toBe(el.screen);
    expect((replace?.args[1] as Screen).route).toBe('/rent/3/-4');
    expect(host.called('toast')[0]?.args[0]).toMatchObject({
      text: 'Prices updated',
      tone: 'info',
    });
  });

  it('compat.unknown_status: treated as error, banner only', async () => {
    const { root, host } = await apply('compat.unknown_status');
    expect(textOf(root)).toContain('Your request is queued.');
    expect(host.calls).toHaveLength(0);
  });
});

describe('states and screens', () => {
  it('state.empty: the list shows its empty state; the empty section only its title', async () => {
    const { root } = await mount('state.empty');
    expect(root.querySelector('ul.list')).toBeNull();
    expect(textOf(root)).toContain('No history');
    const section = [...root.querySelectorAll('section')].at(-1);
    expect(section?.querySelector('.group')).toBeNull();
    expect(section?.querySelector('h2')).not.toBeNull();
  });

  it('state.empty_body: only the title bar', async () => {
    const { root } = await mount('state.empty_body');
    expect(root.querySelector('.body')?.children).toHaveLength(0);
    expect(root.querySelector('.footer')).toBeNull();
  });

  it('state.error: Try again refreshes wallet', async () => {
    const { root, host } = await mount('state.error');
    expect(textOf(root)).toContain('Something went wrong');
    await click(root, 'Try again');
    expect(host.called('invalidate')[0]?.args[0]).toEqual(['wallet']);
  });

  it('state.loading: skeleton rows while the next page loads, then appended rows', async () => {
    const host = new FakeHost();
    let release: () => void = () => undefined;
    const gate = new Promise<void>((r) => {
      release = r;
    });
    host.fetchScreen = async (route: string) => {
      host.calls.push({ method: 'fetchScreen', args: [route] });
      await gate;
      return {
        bui: '1.0',
        id: 'w',
        route,
        presentation: 'push',
        body: [{ type: 'list', id: 'history', rows: [{ title: 'Third' }] }],
      };
    };
    const { root } = await mount('state.loading', { host });
    const list = root.querySelector<BuiList>('bui-list');
    expect(root.querySelectorAll('ul.list > li:not(.skeleton)')).toHaveLength(2);
    expect(root.querySelector('.list-end')).not.toBeNull();
    const loading = list?.loadNext();
    await settle(document.body);
    expect(root.querySelectorAll('li.row-skeleton')).toHaveLength(3);
    expect(host.called('fetchScreen')[0]?.args[0]).toBe('/wallet?cursor=c2');
    release();
    await loading;
    await settle(document.body);
    expect(root.querySelectorAll('li.row-skeleton')).toHaveLength(0);
    expect(textOf(root)).toContain('Third');
    expect(root.querySelector('.list-end')).toBeNull();
  });

  it('state.disabled: controls are inert and announced as disabled', async () => {
    const { root, host } = await mount('state.disabled');
    for (const el of root.querySelectorAll<HTMLInputElement>(
      '.body :is(input, textarea, button)',
    )) {
      const inFieldset = el.closest('fieldset')?.disabled === true;
      expect(el.disabled || inFieldset, el.outerHTML).toBe(true);
    }
    root.querySelector<HTMLButtonElement>('bui-button button')?.click();
    await settle(document.body);
    expect(host.calls).toHaveLength(0);
  });

  it('screen.envelope: title, toolbar share button, sticky footer', async () => {
    const { root } = await mount('screen.envelope');
    expect(root.querySelector('h1')?.textContent).toBe("Ehsan's bakery");
    expect(root.querySelector('[role="toolbar"] button[aria-label="Share"]')).not.toBeNull();
    expect(root.querySelector('.footer button[data-style="primary"]')).not.toBeNull();
  });

  it('screen.update_required: Update opens the trusted store URL directly', async () => {
    const { root, host } = await mount('screen.update_required');
    await click(root, 'Update');
    expect(host.called('confirm')).toHaveLength(0);
    expect(host.called('openUrl')).toHaveLength(1);
  });

  it('theme: a Theme document; coins as `300 ¢` / "300 coins" / "1 coin"', () => {
    const doc = fixture('theme').doc;
    expect(isTheme(doc)).toBe(true);
    if (!isTheme(doc)) return;
    expect(formatCoins(300, doc.coin)).toEqual({ text: '300 ¢', label: '300 coins' });
    expect(formatCoins(1, doc.coin).label).toBe('1 coin');
    expect(DEFAULT_THEME.coin).toEqual(doc.coin);
  });
});

describe('compatibility (§9)', () => {
  it('compat.unknown_component_with_fallback: renders the fallback', async () => {
    const { root } = await mount('compat.unknown_component_with_fallback');
    expect(textOf(root.querySelector('.body') ?? root)).toBe('Before Photos: 3 After');
  });

  it('compat.unknown_component: the native placeholder, the rest renders', async () => {
    const { root } = await mount('compat.unknown_component');
    expect(root.querySelector('bui-placeholder')?.textContent).toContain(UPDATE_TO_SEE);
  });

  it('compat.unknown_action_with_fallback: runs the fallback action', async () => {
    const { root, host } = await mount('compat.unknown_action_with_fallback');
    await click(root, 'Buzz');
    expect(host.called('navigate')[0]?.args[0]).toBe('/wallet');
  });

  it('compat.unknown_action: shows the "update the app" notice only', async () => {
    const { root, host } = await mount('compat.unknown_action');
    const button = root.querySelector<HTMLButtonElement>('.body button');
    button?.click();
    await settle(document.body);
    expect(host.calls.map((c) => c.method)).toEqual(['toast']);
    expect(host.called('toast')[0]?.args[0]).toMatchObject({ text: UPDATE_TO_USE });
  });

  it('compat.unknown_island: renders its fallback banner', async () => {
    const { root } = await mount('compat.unknown_island', { islands: implementedIslands() });
    expect(textOf(root)).toContain('Update the app to buy coins.');
  });

  it('compat.unknown_props_and_values: defaults for unknown enums; label for unknown icon', async () => {
    const { root, host } = await mount('compat.unknown_props_and_values');
    const text = root.querySelector('.body p.text');
    expect(text?.className).toContain('style-body');
    expect(text?.className).toContain('tone-default');
    expect(root.querySelector('.body .stack.v')?.className).toContain('gap-m');
    const btn = control(root, 'Still works');
    expect(btn.dataset.style).toBe('secondary');
    const icon = root.querySelector('.body button.btn-ghost');
    expect(icon?.textContent.trim()).toBe('Launch');
    expect(icon?.querySelector('svg')).toBeNull();
    btn.click();
    await settle(document.body);
    expect(host.called('dismiss')).toHaveLength(1);
  });
});
