import { fireEvent, render } from '@testing-library/react';
import { useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { settleAt, useSheetDrag } from './use-sheet-drag';

describe('where a sheet settles', () => {
  const stops = [400, 750];
  it('goes to the nearest stop, or closes', () => {
    expect(settleAt(420, 0, stops)).toBe(0);
    expect(settleAt(600, 0, stops)).toBe(1);
    expect(settleAt(190, 0, stops)).toBe(-1);
  });
  it('goes on in the direction it is thrown', () => {
    expect(settleAt(380, 1.5, stops)).toBe(-1);
    expect(settleAt(420, -1.5, stops)).toBe(1);
    expect(settleAt(700, 1, stops)).toBe(0);
  });
});

function Sheet({ onSettle }: { onSettle: (i: number) => void }) {
  const [el, setEl] = useState<HTMLElement | null>(null);
  useSheetDrag(el, { stops: () => [400, 750], onSettle });
  return (
    <div ref={setEl} data-testid="sheet">
      <div data-sheet-bar="" data-testid="bar" />
      <div data-testid="content" style={{ overflowY: 'auto' }}>
        text
        <div role="slider" aria-valuenow={0} data-testid="slider" />
        <textarea data-testid="field" style={{ overflowY: 'auto' }} />
      </div>
    </div>
  );
}

function pull(el: HTMLElement, from: number, to: number) {
  const at = (clientY: number) => ({ touches: [{ clientX: 0, clientY }] });
  fireEvent.touchStart(el, at(from));
  fireEvent.touchMove(el, at(from + Math.sign(to - from) * 5));
  fireEvent.touchMove(el, at(to));
}

function show(scrollTop = 0) {
  const onSettle = vi.fn();
  const { getByTestId } = render(<Sheet onSettle={onSettle} />);
  const [sheet, bar, content] = ['sheet', 'bar', 'content'].map((id) => getByTestId(id));
  if (!sheet || !bar || !content) throw new Error('not rendered');
  Object.defineProperty(sheet, 'offsetHeight', { value: 400 });
  Object.defineProperty(content, 'scrollHeight', { value: 900 });
  Object.defineProperty(content, 'clientHeight', { value: 300 });
  content.scrollTop = scrollTop;
  return {
    sheet,
    bar,
    content,
    onSettle,
    slider: getByTestId('slider'),
    field: getByTestId('field'),
  };
}

describe('pulling a sheet', () => {
  it('follows the finger down from its bar, and closes when let go low enough', () => {
    const { sheet, bar, onSettle } = show();
    pull(bar, 100, 400);
    expect(sheet.style.transform).toBe('translateY(295px)');
    fireEvent.touchEnd(bar);
    expect(onSettle).toHaveBeenCalledWith(-1);
  });

  it('grows when it is pulled up', () => {
    const { sheet, content, onSettle } = show();
    pull(content, 600, 200);
    expect(parseFloat(sheet.style.height)).toBeGreaterThan(750);
    fireEvent.touchEnd(content);
    expect(onSettle).toHaveBeenCalledWith(1);
  });

  it('closes from its content only when that is scrolled to its top', () => {
    const scrolled = show(50);
    pull(scrolled.content, 100, 400);
    fireEvent.touchEnd(scrolled.content);
    expect(scrolled.sheet.style.transform).toBe('');
    expect(scrolled.onSettle).not.toHaveBeenCalled();
  });

  it('scrolls the content, not the sheet, from a field that is at its own top', () => {
    const { sheet, onSettle, field } = show(50);
    pull(field, 100, 400);
    fireEvent.touchEnd(field);
    expect(sheet.style.transform).toBe('');
    expect(onSettle).not.toHaveBeenCalled();
  });

  it('leaves sliders and the field being typed in to the finger', () => {
    const { sheet, onSettle, field, slider } = show();
    pull(slider, 100, 400);
    fireEvent.touchEnd(slider);
    field.focus();
    pull(field, 100, 400);
    fireEvent.touchEnd(field);
    expect(sheet.style.transform).toBe('');
    expect(onSettle).not.toHaveBeenCalled();
    field.blur();
    pull(field, 100, 400);
    fireEvent.touchEnd(field);
    expect(onSettle).toHaveBeenCalledWith(-1);
  });

  it('leaves taps alone', () => {
    const { sheet, bar, onSettle } = show();
    fireEvent.touchStart(bar, { touches: [{ clientX: 0, clientY: 100 }] });
    fireEvent.touchMove(bar, { touches: [{ clientX: 1, clientY: 102 }] });
    fireEvent.touchEnd(bar);
    expect(sheet.style.height).toBe('');
    expect(onSettle).not.toHaveBeenCalled();
  });
});
