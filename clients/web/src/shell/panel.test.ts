import { afterEach, describe, expect, it } from 'vitest';
import type { Entry } from './navigator';
import { BaldosaPanel } from './panel';

function entry(presentation: Entry['presentation'] = 'sheet'): Entry {
  return {
    key: 1,
    kind: 'screen',
    route: '/me',
    presentation,
    screen: null,
    status: 'loading',
    error: null,
    pushed: false,
    tile: null,
  };
}

async function sheet(presentation: Entry['presentation'] = 'sheet') {
  const panel = new BaldosaPanel();
  panel.wide = false;
  panel.entries = [entry(presentation)];
  document.body.append(panel);
  await panel.updateComplete;
  const layer = () => panel.renderRoot.querySelector<HTMLElement>('.layer');
  return { panel, layer };
}

describe('<baldosa-panel> bottom sheet', () => {
  afterEach(() => {
    document.body.replaceChildren();
  });

  it('opens fully when its content is scrolled while half open', async () => {
    const { panel, layer } = await sheet();
    expect(layer()?.classList.contains('medium')).toBe(true);
    const up = new WheelEvent('wheel', { deltaY: -40, bubbles: true, cancelable: true });
    layer()?.dispatchEvent(up);
    await panel.updateComplete;
    expect(layer()?.classList.contains('medium')).toBe(true);
    const down = new WheelEvent('wheel', { deltaY: 40, bubbles: true, cancelable: true });
    layer()?.dispatchEvent(down);
    await panel.updateComplete;
    expect(layer()?.classList.contains('large')).toBe(true);
    expect(down.defaultPrevented).toBe(true);
    // Fully open: scrolling scrolls the content again.
    const again = new WheelEvent('wheel', { deltaY: 40, bubbles: true, cancelable: true });
    layer()?.dispatchEvent(again);
    expect(again.defaultPrevented).toBe(false);
  });

  it('leaves full-screen layers alone', async () => {
    const { layer } = await sheet('full_screen');
    const down = new WheelEvent('wheel', { deltaY: 40, bubbles: true, cancelable: true });
    layer()?.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(false);
  });
});
