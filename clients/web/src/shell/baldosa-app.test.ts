import { describe, expect, it } from 'vitest';
import './baldosa-app';

describe('<baldosa-app>', () => {
  it('renders a canvas and a readable message when WebGL2 is unavailable', async () => {
    const el = document.createElement('baldosa-app');
    document.body.append(el);
    await el.updateComplete;
    // happy-dom has no WebGL2, so the shell must fall back gracefully.
    await el.updateComplete;
    const root = el.shadowRoot;
    expect(root?.querySelector('canvas')).not.toBeNull();
    expect(root?.querySelector('[role="alert"]')?.textContent).toContain('WebGL2');
    el.remove();
  });
});
