import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { Screen } from '@ehsandar/bui';
import { Welcome } from './Welcome';

const words = {
  bui: '1.6',
  id: 'page',
  route: '/pages/blocks/welcome',
  presentation: 'push',
  body: [
    { type: 'text', text: 'Hang something', style: 'title' },
    { type: 'rich_text', spans: [{ text: 'It is ' }, { text: 'free', bold: true }] },
  ],
} as Screen;

function show(days: number, page: Screen | null, wide = false) {
  const on = { onClose: vi.fn(), onFind: vi.fn() };
  render(<Welcome open wide={wide} days={days} words={page} report={vi.fn()} {...on} />);
  return on;
}

describe('the card for someone new', () => {
  it('says what the CMS says, and has words of its own without it', () => {
    show(30, words);
    expect(screen.getByRole('heading', { name: 'Hang something' })).toBeTruthy();
    expect(screen.getByText('It is free')).toBeTruthy();
  });

  it('promises the free days there are', () => {
    show(14, null);
    expect(screen.getByText('Pick a free tile. Your first 14 days are on us.')).toBeTruthy();
  });

  it('promises nothing when there are none', () => {
    show(0, words, true);
    expect(screen.getByText('Pick a free tile.')).toBeTruthy();
  });

  it('leads to a free tile, or goes', async () => {
    const on = show(30, null);
    await userEvent.click(screen.getByRole('button', { name: 'Find a free tile' }));
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(on.onFind).toHaveBeenCalledOnce();
    expect(on.onClose).toHaveBeenCalledOnce();
  });
});
