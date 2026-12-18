import { describe, expect, it, vi } from 'vitest';
import { normaliseBase, scopedHistory, scopedLocation, stripBase, withBase } from './base-path';

describe('base path', () => {
  it('normalises Vite base URLs', () => {
    expect(normaliseBase('/')).toBe('');
    expect(normaliseBase('/baldosa/')).toBe('/baldosa');
    expect(normaliseBase('baldosa')).toBe('/baldosa');
    expect(normaliseBase(undefined)).toBe('');
  });

  it('strips and adds the base', () => {
    expect(stripBase('/baldosa/@3,4', '/baldosa')).toBe('/@3,4');
    expect(stripBase('/baldosa', '/baldosa')).toBe('/');
    expect(stripBase('/baldosa/', '/baldosa')).toBe('/');
    expect(stripBase('/baldosas', '/baldosa')).toBe('/baldosas');
    expect(withBase('/', '/baldosa')).toBe('/baldosa/');
    expect(withBase('/me?x=1', '/baldosa')).toBe('/baldosa/me?x=1');
    expect(withBase('https://example.com/', '/baldosa')).toBe('https://example.com/');
    expect(withBase('/me', '')).toBe('/me');
  });

  it('scopes location reads and history writes', () => {
    const loc = { pathname: '/baldosa/me', search: '?a=1', hash: '' };
    const scoped = scopedLocation(loc, '/baldosa');
    expect(scoped.pathname).toBe('/me');
    loc.pathname = '/baldosa/@1,2';
    expect(scoped.pathname).toBe('/@1,2');

    const h = { state: { k: 1 }, pushState: vi.fn(), replaceState: vi.fn(), back: vi.fn() };
    const sh = scopedHistory(h, '/baldosa');
    sh.pushState({}, '', '/wallet');
    sh.replaceState({}, '', '/');
    expect(h.pushState).toHaveBeenCalledWith({}, '', '/baldosa/wallet');
    expect(h.replaceState).toHaveBeenCalledWith({}, '', '/baldosa/');
    expect(sh.state).toEqual({ k: 1 });
  });
});
