import { describe, expect, it } from 'vitest';
import { DEFAULT_THEME } from '../protocol/types';
import { themeCss } from './theme';

describe('theme css', () => {
  it('uses the accents and radius, and never passes unsafe values through', () => {
    const css = themeCss({
      ...DEFAULT_THEME,
      accent: '#E8590C',
      accent_dark: '#FF8A3D',
      corner_radius_dp: 12,
    });
    expect(css).toContain('--brand:#E8590C');
    expect(css).toContain('--brand-light:#E8590C');
    expect(css).toContain('--brand:#FF8A3D');
    expect(css).toContain('--radius:12px');
    const hostile = themeCss({
      ...DEFAULT_THEME,
      accent: 'red;}body{display:none',
      corner_radius_dp: 999,
    });
    expect(hostile).not.toContain('display:none');
    expect(hostile).toContain('--radius:32px');
  });
});
