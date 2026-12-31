/**
 * BUI conformance (bui/docs/server-driven-ui.md §14): every fixture in `bui/contracts/bui-fixtures/`
 * renders, and the behaviours their descriptions promise hold.
 */
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { AudioIsland } from './render/audio';
import { BuiEnvProvider, type IslandRegistry } from './render/context';
import { BuiScreen } from './render/screen';
import { applyResult } from './render/actions';
import { HttpError } from './protocol/api';
import {
  BUI_VERSION,
  DEFAULT_THEME,
  UPDATE_TO_SEE,
  UPDATE_TO_USE,
  type Screen,
} from './protocol/types';
import { callsTo, fakeHost, type FakeHost } from './testing/fake-host';
import { FIXTURES, fixture, screenFixture } from './testing/fixtures';

function show(doc: Screen, host: FakeHost = fakeHost(), islands: IslandRegistry = {}) {
  render(
    <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands }}>
      <BuiScreen screen={doc} />
    </BuiEnvProvider>,
  );
  return host;
}

const click = async (name: string | RegExp) => {
  await userEvent.click(screen.getByRole('button', { name }));
};

describe('every fixture', () => {
  it('loads the whole set', () => {
    expect(FIXTURES.length).toBeGreaterThan(60);
  });

  for (const f of FIXTURES.filter((x) => x.kind === 'screen')) {
    it(`renders ${f.name}`, () => {
      show(f.doc);
      // Only the compat fixtures without a fallback may need the "update the app" placeholder.
      const placeholders = screen.queryAllByText(UPDATE_TO_SEE);
      // …and fixtures newer than the version this renderer implements.
      if (f.conforms && Number(f.since) <= Number(BUI_VERSION))
        expect(placeholders).toHaveLength(0);
    });
  }
});

describe('content', () => {
  it('formats rows, values and coins', () => {
    show(screenFixture('component.row'));
    expect(screen.getByRole('img', { name: 'Ana Pérez' }).textContent).toContain('AP');
    expect(screen.getByRole('group', { name: 'Sessions: 3 active' })).toBeTruthy();
  });

  it('formats key values natively', () => {
    show(screenFixture('component.key_value'));
    expect(screen.getByText('12,345')).toBeTruthy();
    expect(screen.getByText('#E8590C')).toBeTruthy();
  });

  it('shows signed coin amounts', () => {
    show(screenFixture('component.coin_amount'));
    expect(screen.getByText('+300 coins')).toBeTruthy();
    expect(screen.getByText('−120 coins')).toBeTruthy();
  });

  it('draws progress as rings and bars with an accessible name and value', () => {
    show(screenFixture('component.progress'));
    const timer = screen.getByRole('progressbar', { name: '24:59, Focus' });
    expect(timer.getAttribute('aria-valuenow')).toBe('1499');
    expect(timer.getAttribute('aria-valuemin')).toBe('0');
    expect(timer.getAttribute('aria-valuemax')).toBe('1500');
    expect(timer.querySelector('svg')?.getAttribute('class')).toContain('text-destructive');
    expect(screen.getByText('24:59')).toBeTruthy();

    const water = screen.getByRole('progressbar', { name: 'Glasses of water, 3 of 8' });
    expect(water.querySelector('svg')).toBeNull();
    // 20 squares of 5 %: 7 and a half are lit.
    const lit = [...water.querySelectorAll('[data-lit]')].map((x) =>
      Number(x.getAttribute('data-lit')),
    );
    expect(lit).toEqual([...Array<number>(7).fill(1), 0.5, ...Array<number>(12).fill(0)]);

    const over = screen.getByRole('progressbar', { name: 'Over budget' });
    expect(over.getAttribute('aria-valuenow')).toBe('100');
    expect(over.querySelectorAll('[data-lit="1"]')).toHaveLength(20);
    expect(screen.getAllByRole('progressbar', { name: 'Progress' })).toHaveLength(2);
  });

  it('falls back to an accent bar out of 100 for missing or unknown progress props', () => {
    const base = screenFixture('component.progress');
    const body = [{ type: 'progress', value: 40, style: 'spiral', tone: 'neon' }];
    show({ ...base, body } as unknown as Screen);
    const bar = screen.getByRole('progressbar', { name: 'Progress' });
    expect(bar.getAttribute('aria-valuemax')).toBe('100');
    expect(bar.className).toContain('text-success');
    expect(bar.querySelectorAll('[data-lit="1"]')).toHaveLength(8);
  });

  it('draws squares, numbers and a chart with their words', async () => {
    show(screenFixture('component.squares'));
    const life = screen.getByRole('img', { name: '14 days left, 7 more' });
    expect(life.querySelectorAll('[data-lit="on"]')).toHaveLength(14);
    expect(life.querySelectorAll('[data-lit="new"]')).toHaveLength(7);
    expect(life.children).toHaveLength(30);
    const share = screen.getByRole('img', { name: '62% of tiles are lit' });
    expect(share.querySelectorAll('[data-lit="on"]')).toHaveLength(62);
    show(screenFixture('component.stats'));
    expect(screen.getByText('6 more than last week')).toBeTruthy();
    show(screenFixture('component.day_chart'));
    await userEvent.hover(screen.getByRole('button', { name: 'Tue 17 March: 0' }));
    expect(screen.getByText('Tue 17 March: 0')).toBeTruthy();
  });

  it('draws a meter, and a transcript in the direction of each line', () => {
    show(screenFixture('component.meter'));
    const meter = screen.getByRole('meter', { name: 'How loud it is' });
    expect(meter.getAttribute('aria-valuenow')).toBe('60');
    const heights = [...meter.querySelectorAll<HTMLElement>('[data-column]')].map((x) =>
      parseFloat(x.style.height),
    );
    expect(heights).toHaveLength(21);
    expect(Math.max(...heights)).toBe(heights[10]);
    expect(heights[10]).toBe(60);

    show(screenFixture('component.transcript'));
    const said = screen.getByRole('list', { name: 'What was said' });
    expect(said.querySelectorAll('time')).toHaveLength(2);
    expect(screen.getByText('سلام، بله، شروع کنیم.').getAttribute('dir')).toBe('auto');
    expect(screen.getByText('and then we').className).toContain('text-muted-foreground');
    expect(screen.getByText('Nothing was said yet.')).toBeTruthy();
  });

  it('shows what the chosen option would do, and does it', async () => {
    show(screenFixture('component.choice_shows'));
    expect(screen.getByRole('radio', { name: 'Pots' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByRole('img', { name: '7 more days' })).toBeTruthy();
    await userEvent.click(screen.getByRole('radio', { name: /14 days/ }));
    expect(screen.queryByRole('button', { name: 'Add 7 days' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Add 14 days' })).toBeTruthy();
    show(screenFixture('component.pictures'));
    expect(screen.getByRole('button', { name: 'Glaze workshop' })).toBeTruthy();
  });

  it('renders an empty list as its empty state', () => {
    show(screenFixture('state.empty'));
    expect(screen.getByText('No history')).toBeTruthy();
  });
});

describe('fallbacks (§9)', () => {
  it('renders an unknown component’s fallback', () => {
    show(screenFixture('compat.unknown_component_with_fallback'));
    expect(screen.getByText('Photos: 3')).toBeTruthy();
  });

  it('shows the placeholder for an unknown component without fallback', () => {
    show(screenFixture('compat.unknown_component'));
    expect(screen.getByText(UPDATE_TO_SEE)).toBeTruthy();
  });

  it('runs an unknown action’s fallback', async () => {
    const host = show(screenFixture('compat.unknown_action_with_fallback'));
    await click('Buzz');
    expect(callsTo(host, 'navigate')).toEqual([['/wallet', null]]);
  });

  it('tells the user to update for an unknown action without fallback', async () => {
    const host = show(screenFixture('compat.unknown_action'));
    await userEvent.click(screen.getAllByRole('button')[0]!);
    expect(host.toasts.map((t) => t.text)).toContain(UPDATE_TO_USE);
  });

  it('fetches a recording once somebody wants to hear it', async () => {
    const host = fakeHost();
    URL.createObjectURL = () => 'blob:recording';
    URL.revokeObjectURL = () => undefined;
    show(screenFixture('island.audio'), host, { audio: AudioIsland });
    expect(host.calls).toEqual([]);
    await userEvent.click(screen.getByRole('button', { name: /24 Dec, 14:05/ }));
    await waitFor(() => {
      expect(document.querySelector('audio')?.src).toBe('blob:recording');
    });
    expect(host.calls).toEqual([{ method: 'fetchFile', args: ['/v1/memos/01a2a936'] }]);
  });

  it('renders an island’s fallback when the app lacks it, the island when it has it', () => {
    show(screenFixture('island.grid_locator'));
    expect(screen.queryByTestId('locator')).toBeNull();
    const islands: IslandRegistry = { grid_locator: () => <div data-testid="locator" /> };
    show(screenFixture('island.grid_locator'), fakeHost(), islands);
    expect(screen.getByTestId('locator')).toBeTruthy();
  });

  it('uses defaults for unknown enum values', () => {
    show(screenFixture('compat.unknown_props_and_values'));
    for (const b of screen.getAllByRole('button')) {
      if (b.dataset.style) expect(b.dataset.style).toBe('secondary');
    }
  });
});

describe('actions (§4.3)', () => {
  it('calls with params and an idempotency key', async () => {
    const host = show(screenFixture('action.call'));
    await click('Rent for 30 days');
    const [call] = callsTo(host, 'postAction');
    expect(call?.slice(0, 2)).toEqual(['rental.create', { days: 30, x: 3, y: -4 }]);
    expect(call?.[2]).toMatch(/^[0-9a-f-]{36}$/);
  });

  it('reuses the idempotency key when the first attempt got no answer', async () => {
    const host = show(screenFixture('action.call'));
    host.nextResult = new TypeError('network');
    await click('Rent for 30 days');
    host.nextResult = { status: 'ok' };
    await click('Rent for 30 days');
    const keys = callsTo(host, 'postAction').map((c) => c[2]);
    expect(keys[0]).toBe(keys[1]);
    await click('Rent for 30 days');
    expect(callsTo(host, 'postAction')[2]?.[2]).not.toBe(keys[0]);
  });

  it('submits hidden values with their types', async () => {
    const host = show(screenFixture('component.hidden'));
    await click('Save');
    expect(callsTo(host, 'postAction')[0]?.slice(0, 2)).toEqual([
      'listing.save',
      { rental_id: 'r-1', x: 3, agree: true, tags: ['a', 'b'] },
    ]);
  });

  it('submits on Return through the form’s submit action', async () => {
    const host = show(screenFixture('component.form'));
    await userEvent.type(screen.getByLabelText('Display name'), '{Enter}');
    expect(callsTo(host, 'postAction')[0]?.slice(0, 2)).toEqual([
      'profile.update',
      { display_name: 'Ana' },
    ]);
  });

  it('blocks a submit that breaks the declarative rules, then sends it, also from the footer', async () => {
    const host = show(screenFixture('action.submit'));
    await click('Redeem');
    expect(callsTo(host, 'postAction')).toHaveLength(0);
    expect(screen.getByText('Voucher code is required.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Voucher code'), 'WELCOME');
    await click('Redeem (footer)');
    expect(callsTo(host, 'postAction')[0]?.slice(0, 2)).toEqual([
      'voucher.redeem',
      { code: 'WELCOME', source: 'footer' },
    ]);
  });

  it('asks before opening an untrusted link, not a trusted one', async () => {
    const host = show(screenFixture('action.open_url'));
    host.confirmAnswer = false;
    await click('Visit website');
    expect(callsTo(host, 'openUrl')).toHaveLength(0);
    await click('Help');
    expect(callsTo(host, 'openUrl')).toEqual([['https://baldosa.test/help']]);
    expect(callsTo(host, 'confirm')).toHaveLength(1);
  });

  it('copies and toasts', async () => {
    const host = show(screenFixture('action.copy'));
    await click('Copy code');
    expect(callsTo(host, 'copy')).toEqual([['WELCOME-2026']]);
    expect(host.toasts.map((t) => t.text)).toEqual(['Code copied']);
  });

  it('sends a 401 to sign-in', async () => {
    const host = show(screenFixture('action.call'));
    host.nextResult = new HttpError(401, 'unauthenticated', '401');
    await click('Rent for 30 days');
    expect(callsTo(host, 'signIn')).toEqual([[null]]);
  });

  it('confirms before a destructive button', async () => {
    const host = show(screenFixture('action.sign_out'));
    host.confirmAnswer = false;
    await click('Sign out');
    expect(callsTo(host, 'signOut')).toHaveLength(0);
    host.confirmAnswer = true;
    await click('Sign out');
    expect(callsTo(host, 'signOut')).toHaveLength(1);
  });
});

describe('results (§4.4)', () => {
  const resultDoc = (name: string) => {
    const f = fixture(name);
    if (f.kind !== 'action_result') throw new Error(name);
    return f.doc;
  };

  it('ok: toast, invalidate, follow-up', async () => {
    const host = fakeHost();
    await applyResult(resultDoc('result.ok'), { host, scope: null, form: null, source: {} });
    expect(host.toasts).toHaveLength(1);
    expect(callsTo(host, 'invalidate')[0]?.[0]).toEqual(['tile:3:-4', 'chunk:0:-1', 'wallet']);
  });

  it('invalid: errors under fields, banner on the form, focus on the first field', async () => {
    // The text-field fixture's form, with a submit button added.
    const base = screenFixture('component.text_field');
    const form = base.body?.[0];
    if (form?.type !== 'form') throw new Error('expected a form');
    const doc: Screen = {
      ...base,
      body: [
        {
          ...form,
          children: [
            ...(form.children ?? []),
            {
              type: 'button',
              label: 'Save',
              style: 'primary',
              action: { type: 'submit', action_id: 'listing.save' },
            },
          ],
        },
      ],
    };
    const host = show(doc);
    host.nextResult = {
      status: 'invalid',
      field_errors: { title: 'Title must be 80 characters or fewer.', nowhere: 'Elsewhere.' },
      banner: { tone: 'danger', text: 'Please fix the highlighted fields.' },
    };
    await click('Save');
    await waitFor(() => {
      expect(screen.getByText('Title must be 80 characters or fewer.')).toBeTruthy();
    });
    expect(document.activeElement).toBe(screen.getByLabelText('Title'));
    // The form's banner carries the error that has no field on screen.
    const banner = screen
      .getByText('Please fix the highlighted fields. Elsewhere.')
      .closest('[role=alert]');
    expect(banner).toBeTruthy();
  });

  it('unknown status: banner only', async () => {
    const host = fakeHost();
    const banners: unknown[] = [];
    await applyResult(resultDoc('compat.unknown_status'), {
      host,
      scope: {
        screen: screenFixture('component.text'),
        findForm: () => null,
        unsettledForms: () => [],
        showBanner: (b) => banners.push(b),
      },
      form: null,
      source: {},
    });
    expect(banners).toHaveLength(1);
    expect(host.calls.filter((c) => c.method !== 'toast')).toHaveLength(0);
  });

  it('replace swaps the screen', async () => {
    const host = fakeHost();
    const current = screenFixture('component.text');
    await applyResult(resultDoc('result.replace'), {
      host,
      scope: {
        screen: current,
        findForm: () => null,
        unsettledForms: () => [],
        showBanner: () => undefined,
      },
      form: null,
      source: {},
    });
    expect(callsTo(host, 'replace')[0]?.[0]).toBe(current);
  });
});

describe('lists', () => {
  it('fetches the next page when its end scrolls into view', async () => {
    const doc = screenFixture('state.loading');
    const host = fakeHost();
    host.screens.set('/wallet?cursor=c2', {
      ...doc,
      body: [{ type: 'list', id: 'history', rows: [{ title: 'Third row' }] }],
    });
    let trigger: ((entries: { isIntersecting: boolean }[]) => void) | null = null;
    globalThis.IntersectionObserver = class {
      constructor(cb: (entries: { isIntersecting: boolean }[]) => void) {
        trigger = cb;
      }
      observe(): void {
        // The test triggers the callback itself.
      }
      disconnect(): void {
        // Nothing to release.
      }
    } as unknown as typeof IntersectionObserver;
    show(doc, host);
    await act(async () => {
      trigger?.([{ isIntersecting: true }]);
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(screen.getByText('Third row')).toBeTruthy();
    });
    expect(callsTo(host, 'fetchScreen')).toEqual([['/wallet?cursor=c2']]);
  });
});

describe('BUI 1.1', () => {
  it('ticks a task at once and runs the check action, beside the row button', async () => {
    const host = show(screenFixture('state.task_rows'));
    const box = screen.getByRole('checkbox', { name: 'Buy milk' });
    expect(box.closest('button[type=button]:not([role=checkbox])')).toBeNull();
    await userEvent.click(box);
    expect(box.getAttribute('data-state')).toBe('checked');
    expect(callsTo(host, 'postAction')[0]?.slice(0, 2)).toEqual([
      'todos.task.complete',
      { id: '1' },
    ]);
    await click(/^Buy milk/);
    expect(callsTo(host, 'navigate')).toEqual([['/todos/tasks/1', null]]);
  });

  it('shows badges under the title', () => {
    show(screenFixture('state.task_rows'));
    expect(screen.getByText('home')).toBeTruthy();
    expect(screen.getByText('errand')).toBeTruthy();
  });

  it('opens a menu and confirms its destructive item', async () => {
    const host = show(screenFixture('component.menu'));
    await click('Project menu');
    await userEvent.click(await screen.findByRole('menuitem', { name: /Delete project/ }));
    await waitFor(() => {
      expect(callsTo(host, 'confirm')).toHaveLength(1);
    });
    await waitFor(() => {
      expect(callsTo(host, 'postAction')[0]?.slice(0, 2)).toEqual([
        'todos.project.delete',
        { id: '7' },
      ]);
    });
  });
});

describe('forms after a submit', () => {
  it('show the document again after ok, and keep what was typed after invalid', async () => {
    const host = show(screenFixture('action.submit'));
    const field = (): HTMLInputElement => screen.getByLabelText('Voucher code');
    host.nextResult = { status: 'invalid', field_errors: { code: 'Unknown code.' } };
    await userEvent.type(field(), 'WRONG');
    await click('Redeem');
    await waitFor(() => {
      expect(screen.getByText('Unknown code.')).toBeTruthy();
    });
    expect(field().value).toBe('WRONG');
    host.nextResult = { status: 'ok' };
    await click('Redeem');
    await waitFor(() => {
      expect(field().value).toBe('');
    });
  });
});

describe('embed (BUI 1.2)', () => {
  const tips: Screen = {
    bui: '1.2',
    id: 'tips',
    route: '/pages/blocks/listing-tips',
    presentation: 'push',
    title: 'Ignored title',
    body: [
      { type: 'text', text: 'Pick a square picture.', style: 'body', tone: 'default' },
      {
        type: 'embed',
        route: '/pages/deeper',
        fallback: { type: 'text', text: 'Nested fallback', style: 'body', tone: 'default' },
      },
    ],
  };

  it("draws the fetched screen's body in place, one level deep", async () => {
    const host = fakeHost();
    host.screens.set(tips.route, tips);
    show(screenFixture('component.embed'), host);
    expect(await screen.findByText('Pick a square picture.')).toBeTruthy();
    expect(screen.queryByText('Ignored title')).toBeNull();
    expect(screen.getByText('Nested fallback')).toBeTruthy();
    expect(callsTo(host, 'fetchScreen')).toEqual([['/pages/blocks/listing-tips']]);
  });

  it('shows the fallback when the content cannot be loaded', async () => {
    show(screenFixture('component.embed'));
    expect(await screen.findByText('What a listing gets you')).toBeTruthy();
  });
});

describe('BUI 1.3', () => {
  const html = document.documentElement;
  // jsdom has no print dialog.
  const stubPrint = () => {
    const print = vi.fn();
    vi.stubGlobal('print', print);
    return print;
  };
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('marks the page as an A4 document while the screen is shown, and prints from the toolbar', async () => {
    const print = stubPrint();
    const { unmount } = render(
      <BuiEnvProvider env={{ host: fakeHost(), theme: DEFAULT_THEME, islands: {} }}>
        <BuiScreen screen={screenFixture('screen.document')} />
      </BuiEnvProvider>,
    );
    expect(html.dataset.buiDocument).toBe('a4');
    expect(html.dataset.buiLook).toBe('paper');
    expect(document.querySelector('[data-bui-sheet="paper"]')?.textContent).toContain('Ana Pérez');
    expect(document.querySelector('header')?.hasAttribute('data-bui-chrome')).toBe(true);
    await click('Print');
    expect(print).toHaveBeenCalledTimes(1);
    unmount();
    expect(html.dataset.buiDocument).toBeUndefined();
    expect(html.dataset.buiLook).toBeUndefined();
  });

  it('offers the file name as the page title while printing, then puts the title back', () => {
    document.title = 'baldosa.app';
    show(screenFixture('screen.document'));
    window.dispatchEvent(new Event('beforeprint'));
    expect(document.title).toBe('Ana Pérez – CV');
    window.dispatchEvent(new Event('afterprint'));
    expect(document.title).toBe('baldosa.app');
  });

  it('leaves the page alone for screens without a document', () => {
    show(screenFixture('component.hstack_wrap'));
    expect(html.dataset.buiDocument).toBeUndefined();
    expect(screen.getByText('Kubernetes')).toBeTruthy();
  });

  it('opens the print dialog', async () => {
    const print = stubPrint();
    show(screenFixture('action.print'));
    await click('Print');
    expect(print).toHaveBeenCalledTimes(1);
  });
});
