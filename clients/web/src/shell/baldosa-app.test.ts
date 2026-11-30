import { afterEach, describe, expect, it, vi } from 'vitest';
import { FIXTURE_CONFIG } from '../grid/fixture';
import './baldosa-app';

async function mount() {
  const el = document.createElement('baldosa-app');
  document.body.append(el);
  await el.updateComplete;
  // Let the config request settle and the shell re-render.
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
  await el.updateComplete;
  return el;
}

describe('<baldosa-app>', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    document.body.innerHTML = '';
  });

  it('loads /v1/config, then explains that WebGL2 is unavailable', async () => {
    const urls: string[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn((url: string) => {
        urls.push(url);
        return Promise.resolve(new Response(JSON.stringify(FIXTURE_CONFIG)));
      }),
    );
    const el = await mount();
    expect(urls).toEqual(['http://localhost:8080/v1/config']);
    const root = el.shadowRoot;
    expect(root?.querySelector('canvas')).not.toBeNull();
    // happy-dom has no WebGL2, so the shell must fall back gracefully.
    expect(root?.querySelector('[role="alert"]')?.textContent).toContain('WebGL2');
  });

  it('offers a retry when the server cannot be reached', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(() => Promise.reject(new TypeError('offline'))),
    );
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const el = await mount();
    const alert = el.shadowRoot?.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain('could not reach');
    expect(alert?.querySelector('button')?.textContent).toContain('Try again');
  });
});
