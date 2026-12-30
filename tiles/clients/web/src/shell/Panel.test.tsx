import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BuiEnvProvider, DEFAULT_THEME, type BuiHost, type Screen } from '@ehsandar/bui';
import type { Entry } from './navigator';
import { Panel, detentsOf } from './Panel';

function entry(key: number, title: string, presentation: Entry['presentation'] = 'sheet'): Entry {
  const screen: Screen = { bui: '1.1', id: title, route: `/${title}`, presentation, title };
  return {
    key,
    kind: 'screen',
    route: `/${title}`,
    presentation,
    screen,
    status: 'ready',
    error: null,
    pushed: true,
    tile: null,
  };
}

function show(entries: Entry[], wide: boolean) {
  const handlers = { onBack: vi.fn(), onClose: vi.fn(), onRetry: vi.fn() };
  render(
    <BuiEnvProvider env={{ host: {} as BuiHost, theme: DEFAULT_THEME, islands: {} }}>
      <Panel entries={entries} busy={false} wide={wide} {...handlers} />
    </BuiEnvProvider>,
  );
  return handlers;
}

describe('panel', () => {
  it('is a side panel on wide screens: Back below the top screen, Close always', async () => {
    const h = show([entry(1, 'tile'), entry(2, 'wallet', 'push')], true);
    expect(screen.queryByRole('button', { name: 'Expand' })).toBeNull();
    // The lower screen stays mounted but hidden.
    expect(
      screen.getByRole('heading', { name: 'tile', hidden: true }).closest('[hidden]'),
    ).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(h.onBack).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(h.onClose).toHaveBeenCalledTimes(1);
  });

  it('is a bottom sheet on narrow screens that opens fully from its handle', async () => {
    show([entry(1, 'tile')], false);
    const dialog = screen.getByRole('dialog');
    expect(dialog.className).toContain('max-h-[62%]');
    await userEvent.click(screen.getByRole('button', { name: 'Expand' }));
    expect(screen.getByRole('button', { name: 'Collapse' })).toBeTruthy();
    expect(dialog.className).not.toContain('max-h-[62%]');
  });

  it('says where the card under the pointer leads', async () => {
    const card = entry(1, 'mine');
    const body = [
      {
        type: 'card',
        children: [
          { type: 'row', title: 'Boat', action: { type: 'navigate', route: '/tile/3/-4' } },
          { type: 'text', text: '14 days left' },
        ],
      },
    ] as unknown as Screen['body'];
    const onPoint = vi.fn();
    render(
      <BuiEnvProvider env={{ host: {} as BuiHost, theme: DEFAULT_THEME, islands: {} }}>
        <Panel
          entries={[{ ...card, screen: { ...card.screen!, body } }]}
          busy={false}
          wide
          onBack={vi.fn()}
          onClose={vi.fn()}
          onRetry={vi.fn()}
          onPoint={onPoint}
        />
      </BuiEnvProvider>,
    );
    await userEvent.hover(screen.getByText('14 days left'));
    expect(onPoint).toHaveBeenLastCalledWith('/tile/3/-4');
    await userEvent.hover(screen.getByRole('heading', { name: 'mine' }));
    expect(onPoint).toHaveBeenLastCalledWith(null);
  });

  it('starts a screen that replaced another at its top', () => {
    const env = { host: {} as BuiHost, theme: DEFAULT_THEME, islands: {} };
    const panel = (e: Entry) => (
      <BuiEnvProvider env={env}>
        <Panel
          entries={[e]}
          busy={false}
          wide={false}
          onBack={vi.fn()}
          onClose={vi.fn()}
          onRetry={vi.fn()}
        />
      </BuiEnvProvider>
    );
    const { container, rerender } = render(panel(entry(1, 'form')));
    const scroller = () => container.querySelector('[data-entry="1"]')!;
    scroller().scrollTop = 300;
    // The same entry, now showing another route (a `replace` navigation).
    rerender(panel(entry(1, 'confirm')));
    expect(screen.getByRole('heading', { name: 'confirm' })).toBeTruthy();
    expect(scroller().scrollTop).toBe(0);
  });

  it('slides in, and is seen sliding out before it is gone', async () => {
    const env = { host: {} as BuiHost, theme: DEFAULT_THEME, islands: {} };
    const panel = (entries: Entry[]) => (
      <BuiEnvProvider env={env}>
        <Panel
          entries={entries}
          busy={false}
          wide={false}
          onBack={vi.fn()}
          onClose={vi.fn()}
          onRetry={vi.fn()}
        />
      </BuiEnvProvider>
    );
    const { container, rerender } = render(panel([entry(1, 'tile')]));
    const dialog = () => container.querySelector('[role="dialog"]');
    expect(dialog()?.getAttribute('data-state')).toBe('open');
    expect(dialog()?.className).toContain('slide-in-from-bottom');
    await userEvent.click(screen.getByRole('button', { name: 'Expand' }));
    expect(dialog()?.className).not.toContain('max-h-[62%]');
    rerender(panel([]));
    expect(dialog()?.getAttribute('data-state')).toBe('closed');
    expect(dialog()?.hasAttribute('inert')).toBe(true);
    await waitFor(() => {
      expect(dialog()).toBeNull();
    });
    rerender(panel([entry(2, 'tile')]));
    expect(dialog()?.className).toContain('max-h-[62%]');
  });

  it('shows root screens full screen without Close', () => {
    show([entry(1, 'update', 'root')], false);
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Expand' })).toBeNull();
  });

  it('ignores detents it does not know', () => {
    const e = entry(1, 'tile');
    if (e.screen) e.screen = { ...e.screen, detents: ['large', 'huge' as never] };
    expect(detentsOf(e)).toEqual(['large']);
    expect(detentsOf(null)).toEqual(['medium', 'large']);
  });
});
