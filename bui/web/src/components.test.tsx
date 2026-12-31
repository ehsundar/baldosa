/** The shared components that no fixture reaches, and when they show (bui/docs/design-system.md). */
import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { LoadingOver, WaitingFor } from './components/ui/loading';
import { Progress } from './components/ui/progress';
import { DaySquares, PartOfWhole, percentOf } from './components/ui/squares';
import { DayChart, Stat, squareUnit } from './components/ui/stat';
import { cn } from './lib/utils';
import { formatCount } from './protocol/format';
import { DEFAULT_THEME, type Screen } from './protocol/types';
import { BuiEnvProvider } from './render/context';
import { BuiScreen } from './render/screen';
import { textStyle } from './render/styles';
import { fakeHost, type FakeHost } from './testing/fake-host';

const later = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const lit = (el: HTMLElement, what: string) => el.querySelectorAll(`[data-lit="${what}"]`).length;

function show(body: unknown[], host: FakeHost = fakeHost()) {
  const doc = { bui: '1.0', id: 'x', route: '/x', title: 'X', body } as unknown as Screen;
  render(
    <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands: {} }}>
      <BuiScreen screen={doc} />
    </BuiEnvProvider>,
  );
}

describe('type', () => {
  it('keeps digits out of the display face', () => {
    expect(textStyle('title', 'Your tile is on the wall')).toContain('font-display');
    expect(textStyle('title', 'Add 30 days')).not.toContain('font-display');
    expect(textStyle('title', '۳۰ روز')).not.toContain('font-display');
  });

  it('joins our text sizes with colours', () => {
    expect(cn('text-body text-destructive')).toBe('text-body text-destructive');
    expect(cn('text-body', 'text-small')).toBe('text-small');
    expect(cn('rounded-md', 'rounded-tile')).toBe('rounded-tile');
  });
});

describe('a screen without a name', () => {
  it('says what it is about in its place, once', () => {
    const doc = {
      bui: '1.9',
      id: 'up',
      route: '/up',
      body: [
        { type: 'text', text: 'You are on the wall', style: 'title' },
        { type: 'text', text: 'Anyone can see it now.' },
      ],
    } as unknown as Screen;
    render(
      <BuiEnvProvider env={{ host: fakeHost(), theme: DEFAULT_THEME, islands: {} }}>
        <BuiScreen screen={doc} trailing={<button type="button">Close</button>} />
      </BuiEnvProvider>,
    );
    expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('You are on the wall');
    expect(screen.getAllByText('You are on the wall')).toHaveLength(1);
    expect(screen.getByText('Anyone can see it now.')).toBeTruthy();
  });
});

describe('numbers', () => {
  it('are exact below a thousand and rounded down above', () => {
    expect([0, 999, 1000, 1290].map(formatCount)).toEqual(['0', '999', '1k', '1.2k']);
  });

  it('never call something nothing, or nearly all all', () => {
    expect([percentOf(0, 9), percentOf(1, 1000), percentOf(999, 1000), percentOf(9, 9)]).toEqual([
      0, 1, 99, 100,
    ]);
    expect(percentOf(1, 0)).toBe(0);
  });

  it('give a square a unit that keeps the tallest day at eight', () => {
    expect([0, 8, 9, 16, 17, 40, 41, 80, 81].map(squareUnit)).toEqual([
      1, 1, 2, 2, 5, 5, 10, 10, 20,
    ]);
    expect(squareUnit(Number.NaN)).toBe(1);
  });
});

describe('squares', () => {
  it('light days, and brighter the ones being added', () => {
    render(<DaySquares left={12} added={7} />);
    const days = screen.getByRole('img', { name: '19 of 30 days' });
    expect([lit(days, 'on'), lit(days, 'new'), lit(days, 'off')]).toEqual([12, 7, 11]);
  });

  it('go on past thirty days', () => {
    render(<DaySquares left={45} />);
    expect(lit(screen.getByRole('img', { name: '45 days' }), 'on')).toBe(45);
  });

  it('are always a hundred for a share', () => {
    render(<PartOfWhole value={1} of={3} />);
    const share = screen.getByRole('img', { name: '33%' });
    expect([lit(share, 'on'), lit(share, 'off')]).toEqual([33, 67]);
  });

  it('fill from the left for progress, within its ends', () => {
    render(<Progress value={3} max={4} squares={5} aria-label="Uploading" />);
    const bar = screen.getByRole('progressbar', { name: 'Uploading' });
    expect(lit(bar, '1')).toBe(3);
    expect(lit(bar, '0.75')).toBe(1);
    render(<Progress value={9} max={4} aria-label="Over" />);
    expect(screen.getByRole('progressbar', { name: 'Over' }).getAttribute('aria-valuenow')).toBe(
      '4',
    );
  });
});

describe('stats', () => {
  it('say what the number counts', () => {
    render(<Stat value={1240} label="people saw it" change="200 more than last week" />);
    expect(screen.getByText('1.2k')).toBeTruthy();
    expect(screen.getByText('200 more than last week')).toBeTruthy();
  });

  it('show the number of the day that is pressed, and what a square is', () => {
    const days = [
      { label: 'Friday', value: 3 },
      { label: 'Saturday', value: 14 },
    ];
    render(<DayChart days={days} label="Visits" first="Friday" last="Today" />);
    expect(screen.getByText('One square is 2')).toBeTruthy();
    expect(screen.queryByText('Saturday: 14')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Saturday: 14' }));
    expect(screen.getByText('Saturday: 14')).toBeTruthy();
  });
});

describe('waits', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('show loading only after 300 ms', async () => {
    render(<LoadingOver />);
    await later(299);
    expect(screen.queryByRole('status', { name: 'Loading' })).toBeNull();
    await later(1);
    expect(screen.getByRole('status', { name: 'Loading' })).toBeTruthy();
  });

  it('say what is happening after 1 s, are honest at 10 s and offer a way out at 30 s', async () => {
    const retry = vi.fn();
    render(<WaitingFor title="Putting it on the wall" text="A few seconds." onRetry={retry} />);
    await later(999);
    expect(screen.queryByText('Putting it on the wall')).toBeNull();
    await later(1);
    expect(screen.getByText('A few seconds.')).toBeTruthy();
    await later(9000);
    expect(screen.getByText('Still trying')).toBeTruthy();
    expect(screen.queryByRole('button')).toBeNull();
    await later(20_000);
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it('keep a button as it is for 300 ms, and take one press', async () => {
    let answer: (v: { status: 'ok' }) => void = () => undefined;
    const postAction = vi.fn(
      () =>
        new Promise<{ status: 'ok' }>((done) => {
          answer = done;
        }),
    );
    show(
      [{ type: 'button', label: 'Save', action: { type: 'call', id: 'x.save' } }],
      fakeHost({ postAction }),
    );
    const button = screen.getByRole<HTMLButtonElement>('button', { name: 'Save' });
    fireEvent.click(button);
    fireEvent.click(button);
    await later(250);
    expect(postAction).toHaveBeenCalledOnce();
    expect(button.disabled).toBe(false);
    await later(100);
    expect(button.disabled).toBe(true);
    expect(button.textContent).toContain('Save');
    answer({ status: 'ok' });
    await later(0);
    expect(button.disabled).toBe(false);
  });
});

describe('fields', () => {
  const form = (...children: unknown[]) => [{ type: 'form', id: 'f', children }];
  const name = { type: 'text_field', name: 'n', label: 'Name', required: true, max_len: 80 };

  it('are checked when they are left, not while writing nor untouched', async () => {
    show(form({ ...name, min_len: 3 }));
    const input = screen.getByLabelText('Name');
    fireEvent.focus(input);
    fireEvent.blur(input);
    await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(input.getAttribute('aria-invalid')).toBeNull();
    fireEvent.change(input, { target: { value: 'ab' } });
    expect(input.getAttribute('aria-invalid')).toBeNull();
    fireEvent.change(input, { target: { value: '' } });
    // Leaving it by pressing something: the page stays put until the press is over.
    fireEvent.pointerDown(document.body);
    fireEvent.blur(input);
    await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(input.getAttribute('aria-invalid')).toBeNull();
    fireEvent.pointerUp(document.body);
    await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(input.getAttribute('aria-invalid')).toBe('true');
  });

  it('say what is optional only beside something required', () => {
    show(form(name, { type: 'text_field', name: 'l', label: 'Link' }));
    expect(screen.getByLabelText('Link · optional')).toBeTruthy();
    expect(screen.getByLabelText('Name')).toBeTruthy();
  });

  it('count a required picture as something required', () => {
    const picture = { type: 'native', island: 'x', props: { required: true } };
    show(form(picture, { type: 'text_field', name: 'l', label: 'Link' }));
    expect(screen.getByLabelText('Link · optional')).toBeTruthy();
  });

  it('do not mark a form where nothing is required', () => {
    show(form({ type: 'text_field', name: 'q', label: 'Search' }));
    expect(screen.queryByText(/optional/)).toBeNull();
  });
});
