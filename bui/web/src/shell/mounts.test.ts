import { describe, expect, it } from 'vitest';
import { inApp, inward, mountOf, outward, type Mount } from './mounts';

const baldosa: Mount = {
  id: 'baldosa',
  prefix: '/baldosa',
  target: '/admin',
  apiBaseUrl: '/baldosa/api',
  appPath: '/baldosa',
};
const cms: Mount = {
  ...baldosa,
  id: 'cms',
  prefix: '/cms',
  apiBaseUrl: '/cms/api',
  appPath: '/cms',
};

describe('mounts', () => {
  it('finds the mount of a route by whole segments', () => {
    expect(mountOf([baldosa, cms], '/baldosa')).toBe(baldosa);
    expect(mountOf([baldosa, cms], '/baldosa/users/1')).toBe(baldosa);
    expect(mountOf([baldosa, cms], '/baldosa?q=1')).toBe(baldosa);
    expect(mountOf([baldosa, cms], '/cms/pages')).toBe(cms);
    expect(mountOf([baldosa, cms], '/baldosas')).toBeNull();
    expect(mountOf([baldosa, cms], '/')).toBeNull();
  });

  it('translates routes both ways', () => {
    expect(inward(baldosa, '/baldosa')).toBe('/admin');
    expect(inward(baldosa, '/baldosa/users?q=a')).toBe('/admin/users?q=a');
    expect(outward(baldosa, '/admin')).toBe('/baldosa');
    expect(outward(baldosa, '/admin/users/7')).toBe('/baldosa/users/7');
    expect(outward(baldosa, '/admin?before=3')).toBe('/baldosa?before=3');
    expect(outward(baldosa, '/administer')).toBeNull();
    expect(outward(baldosa, '/tile/1/2')).toBeNull();
    expect(inApp(baldosa, '/tile/1/2')).toBe('/baldosa/tile/1/2');
  });
});
