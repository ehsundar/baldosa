import { describe, expect, it, vi } from 'vitest';
import type { Entry } from './navigator';
import { Router, adminSite, URL_UPDATE_THROTTLE_MS, readRoute } from './router';

function fakeHistory(path: string, search = '') {
  const loc = { pathname: path, search, hash: '' };
  const log: string[] = [];
  const hist = {
    state: null as unknown,
    pushState(state: unknown, _t: string, url: string) {
      log.push(`push ${url}`);
      this.state = state;
      loc.pathname = url.split('?')[0] ?? url;
    },
    replaceState(state: unknown, _t: string, url: string) {
      log.push(`replace ${url}`);
      this.state = state;
      loc.pathname = url.split('?')[0] ?? url;
    },
  };
  return { loc, hist, log };
}

describe('readRoute', () => {
  it('treats a shared link as a tile route and a rewritten view as a view route', () => {
    const { loc, hist } = fakeHistory('/@12,-4');
    expect(readRoute({ location: loc, history: hist })).toEqual({
      tile: { x: 12, y: -4 },
      kind: 'tile',
      zoom: null,
    });
    hist.state = { tiles: 'view' };
    expect(readRoute({ location: loc, history: hist })?.kind).toBe('view');
  });

  it('reads the zoom of a link that has one', () => {
    const { loc, hist } = fakeHistory('/@12,-4,48z');
    expect(readRoute({ location: loc, history: hist })).toEqual({
      tile: { x: 12, y: -4 },
      kind: 'tile',
      zoom: 48,
    });
  });

  it('reads a link that the static host percent-encoded (/@3,4 → /%403%2C4)', () => {
    const { loc, hist } = fakeHistory('/%403%2C4%2C48z');
    expect(readRoute({ location: loc, history: hist })).toEqual({
      tile: { x: 3, y: 4 },
      kind: 'tile',
      zoom: 48,
    });
    loc.pathname = '/%E0%A4%A';
    expect(readRoute({ location: loc, history: hist })).toBeNull();
  });

  it('ignores paths that are not deep links', () => {
    const { loc, hist } = fakeHistory('/@1,2/');
    expect(readRoute({ location: loc, history: hist })).toBeNull();
    loc.pathname = '/';
    expect(readRoute({ location: loc, history: hist })).toBeNull();
  });
});

describe('Router', () => {
  function setup(path = '/', search = '') {
    const h = fakeHistory(path, search);
    let now = 0;
    const timers: { fn: () => void; at: number }[] = [];
    const router = new Router({
      location: h.loc,
      history: h.hist,
      now: () => now,
      setTimer: (fn, ms) => {
        const t = { fn, at: now + ms };
        timers.push(t);
        return t;
      },
      clearTimer: (t) => {
        timers.splice(timers.indexOf(t as (typeof timers)[number]), 1);
      },
    });
    const advance = (ms: number) => {
      now += ms;
      for (const t of [...timers]) {
        if (t.at <= now) {
          timers.splice(timers.indexOf(t), 1);
          t.fn();
        }
      }
    };
    return { router, ...h, advance };
  }

  it('pushes a deep link when a tile is selected, keeping the query', () => {
    const t = setup('/', '?fixture=64');
    t.router.selectTile({ x: 3, y: -30 });
    expect(t.log).toEqual(['push /@3,-30?fixture=64']);
    t.router.selectTile({ x: 3, y: -30 });
    expect(t.log).toHaveLength(1);
  });

  it("drops a screen's query from wall URLs but keeps the shell's dev parameters", () => {
    const t = setup('/listing/edit', '?rental=abc&fixture=64');
    t.router.viewChanged({ x: 1, y: 2 }, 48);
    expect(t.log).toEqual(['replace /@1,2,48z?fixture=64']);
    const clean = setup('/listing/edit', '?rental=abc');
    clean.router.selectTile({ x: 3, y: 4 }, 48);
    expect(clean.log).toEqual(['push /@3,4,48z']);
  });

  it('writes the zoom with the centre, and rewrites the URL when only the zoom changes', () => {
    const t = setup('/');
    t.router.viewChanged({ x: 1, y: 2 }, 48);
    expect(t.log).toEqual(['replace /@1,2,48z']);
    t.advance(URL_UPDATE_THROTTLE_MS);
    t.router.viewChanged({ x: 1, y: 2 }, 96);
    expect(t.log).toEqual(['replace /@1,2,48z', 'replace /@1,2,96z']);
    t.advance(URL_UPDATE_THROTTLE_MS);
    t.router.viewChanged({ x: 1, y: 2 }, 96);
    expect(t.log).toHaveLength(2);
    t.router.selectTile({ x: 5, y: 5 }, 96);
    expect(t.log.at(-1)).toBe('push /@5,5,96z');
  });

  it('throttles replaceState while panning and writes the latest centre', () => {
    const t = setup();
    t.router.viewChanged({ x: 0, y: 0 });
    t.router.viewChanged({ x: 1, y: 0 });
    t.router.viewChanged({ x: 2, y: 0 });
    expect(t.log).toEqual(['replace /@0,0']);
    t.advance(URL_UPDATE_THROTTLE_MS);
    expect(t.log).toEqual(['replace /@0,0', 'replace /@2,0']);
    expect(t.hist.state).toEqual({ tiles: 'view' });
  });

  it('clearing the selection turns the route into a view without a new entry', () => {
    const t = setup('/@5,5');
    t.router.clearSelection({ x: 5, y: 5 });
    expect(t.log).toEqual(['replace /@5,5']);
    expect(t.router.current()?.kind).toBe('view');
  });
});

describe('wall URLs', () => {
  it('are the root and deep links, never screen routes', async () => {
    const { onWallUrl } = await import('./controller');
    expect(onWallUrl('/')).toBe(true);
    expect(onWallUrl('/@3,-4')).toBe(true);
    expect(onWallUrl('/@3,-4,48z')).toBe(true);
    expect(onWallUrl('/rent/-1/-2')).toBe(false);
    expect(onWallUrl('/wallet')).toBe(false);
  });
});

describe('a tap beside a sheet', () => {
  it('only closes the sheet on a phone; beside a side panel it is a tap on the wall', async () => {
    const { tapBesideSheet } = await import('./controller');
    const closeAll = vi.fn();
    const open = { top: {} as Entry, closeAll };
    expect(tapBesideSheet(true, open)).toBe(false);
    expect(tapBesideSheet(false, { top: null, closeAll })).toBe(false);
    expect(tapBesideSheet(false, null)).toBe(false);
    expect(closeAll).not.toHaveBeenCalled();
    expect(tapBesideSheet(false, open)).toBe(true);
    expect(closeAll).toHaveBeenCalledTimes(1);
  });
});

it('sends the admin to the admin site, but not for a sheet about one picture', () => {
  expect(adminSite('/admin')).toBe('/admin/tiles');
  expect(adminSite('/admin/listings/1/hide')).toBeNull();
  expect(adminSite('/me')).toBeNull();
});
