import { describe, expect, it, vi } from 'vitest';
import { normaliseBase, scopedHistory, scopedLocation, stripBase, withBase } from './base-path';

describe('base path', () => {
  it('normalises Vite base URLs', () => {
    expect(normaliseBase('/')).toBe('');
    expect(normaliseBase('/tiles/')).toBe('/tiles');
    expect(normaliseBase('tiles')).toBe('/tiles');
    expect(normaliseBase(undefined)).toBe('');
  });

  it('strips and adds the base', () => {
    expect(stripBase('/tiles/@3,4', '/tiles')).toBe('/@3,4');
    expect(stripBase('/tiles', '/tiles')).toBe('/');
    expect(stripBase('/tiles/', '/tiles')).toBe('/');
    expect(stripBase('/tilesx', '/tiles')).toBe('/tilesx');
    expect(withBase('/', '/tiles')).toBe('/tiles/');
    expect(withBase('/me?x=1', '/tiles')).toBe('/tiles/me?x=1');
    expect(withBase('https://example.com/', '/tiles')).toBe('https://example.com/');
    expect(withBase('/me', '')).toBe('/me');
  });

  it('scopes location reads and history writes', () => {
    const loc = { pathname: '/tiles/me', search: '?a=1', hash: '' };
    const scoped = scopedLocation(loc, '/tiles');
    expect(scoped.pathname).toBe('/me');
    loc.pathname = '/tiles/@1,2';
    expect(scoped.pathname).toBe('/@1,2');

    const h = { state: { k: 1 }, pushState: vi.fn(), replaceState: vi.fn(), back: vi.fn() };
    const sh = scopedHistory(h, '/tiles');
    sh.pushState({}, '', '/wallet');
    sh.replaceState({}, '', '/');
    expect(h.pushState).toHaveBeenCalledWith({}, '', '/tiles/wallet');
    expect(h.replaceState).toHaveBeenCalledWith({}, '', '/tiles/');
    expect(sh.state).toEqual({ k: 1 });
  });
});
