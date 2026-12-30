import { describe, expect, it } from 'vitest';
import { elsewhere, elsewhereInApp, inApp, inward, mountOf, outward, type Mount } from './mounts';

const tiles: Mount = {
  id: 'tiles',
  prefix: '/tiles',
  target: '/admin',
  apiBaseUrl: '/tiles/api',
  appPath: '/tiles',
};
const cms: Mount = {
  ...tiles,
  id: 'cms',
  prefix: '/c',
  apiBaseUrl: '/c/api',
  appPath: '/c',
};

describe('mounts', () => {
  it('finds the mount of a route by whole segments', () => {
    expect(mountOf([tiles, cms], '/tiles')).toBe(tiles);
    expect(mountOf([tiles, cms], '/tiles/users/1')).toBe(tiles);
    expect(mountOf([tiles, cms], '/tiles?q=1')).toBe(tiles);
    expect(mountOf([tiles, cms], '/c/pages')).toBe(cms);
    expect(mountOf([tiles, cms], '/tilesx')).toBeNull();
    expect(mountOf([tiles, cms], '/')).toBeNull();
  });

  it('translates routes both ways', () => {
    expect(inward(tiles, '/tiles')).toBe('/admin');
    expect(inward(tiles, '/tiles/users?q=a')).toBe('/admin/users?q=a');
    expect(outward(tiles, '/admin')).toBe('/tiles');
    expect(outward(tiles, '/admin/users/7')).toBe('/tiles/users/7');
    expect(outward(tiles, '/admin?before=3')).toBe('/tiles?before=3');
    expect(outward(tiles, '/administer')).toBeNull();
    expect(outward(tiles, '/tile/1/2')).toBeNull();
    expect(inApp(tiles, '/tile/1/2')).toBe('/tiles/tile/1/2');
  });

  it('finds another app by its id', () => {
    const all = [tiles, cms];
    expect(elsewhere(all, tiles, '/admin/~cms/pages?q=a')).toEqual({
      mount: cms,
      route: '/admin/pages?q=a',
    });
    expect(elsewhere(all, tiles, '/admin/~cms')).toEqual({ mount: cms, route: '/admin' });
    expect(elsewhere(all, tiles, '/admin/~gone/pages')).toBeNull();
    expect(elsewhere(all, tiles, '/admin/pages')).toBeNull();
    expect(elsewhere(all, tiles, '/~cms/pages')).toBeNull();
    expect(elsewhereInApp(all, '/~cms/pages')).toBe('/c/pages');
    expect(elsewhereInApp(all, '/~gone/pages')).toBeNull();
    expect(elsewhereInApp(all, '/tile/1/2')).toBeNull();
  });
});
