import { describe, expect, it } from 'vitest';
import {
  hexToHsv,
  hexToRgb,
  hsvToHex,
  hsvToRgb,
  hueColour,
  normaliseHex,
  rgbToHex,
  rgbToHsv,
} from './colour';

describe('colour conversion', () => {
  it('normalises hex input to upper-case #RRGGBB', () => {
    expect(normaliseHex('#e8590c')).toBe('#E8590C');
    expect(normaliseHex('  e8590c ')).toBe('#E8590C');
    expect(normaliseHex('#abc')).toBe('#AABBCC');
    expect(normaliseHex('abc')).toBe('#AABBCC');
    expect(normaliseHex('#abcd')).toBeNull();
    expect(normaliseHex('red')).toBeNull();
    expect(normaliseHex('')).toBeNull();
  });

  it('round-trips hex and RGB', () => {
    expect(hexToRgb('#E8590C')).toEqual({ r: 232, g: 89, b: 12 });
    expect(rgbToHex({ r: 232, g: 89, b: 12 })).toBe('#E8590C');
    expect(rgbToHex({ r: 300, g: -4, b: 15.6 })).toBe('#FF0010');
    expect(hexToRgb('nope')).toBeNull();
  });

  it('converts primaries and greys to HSV', () => {
    expect(rgbToHsv({ r: 255, g: 0, b: 0 })).toEqual({ h: 0, s: 1, v: 1 });
    expect(rgbToHsv({ r: 0, g: 255, b: 0 })).toEqual({ h: 120, s: 1, v: 1 });
    expect(rgbToHsv({ r: 0, g: 0, b: 255 })).toEqual({ h: 240, s: 1, v: 1 });
    expect(rgbToHsv({ r: 255, g: 0, b: 255 }).h).toBe(300);
    expect(rgbToHsv({ r: 128, g: 128, b: 128 })).toMatchObject({ h: 0, s: 0 });
    expect(rgbToHsv({ r: 0, g: 0, b: 0 })).toEqual({ h: 0, s: 0, v: 0 });
  });

  it('converts HSV to RGB in every sextant', () => {
    expect(hsvToHex({ h: 0, s: 1, v: 1 })).toBe('#FF0000');
    expect(hsvToHex({ h: 60, s: 1, v: 1 })).toBe('#FFFF00');
    expect(hsvToHex({ h: 120, s: 1, v: 1 })).toBe('#00FF00');
    expect(hsvToHex({ h: 180, s: 1, v: 1 })).toBe('#00FFFF');
    expect(hsvToHex({ h: 240, s: 1, v: 1 })).toBe('#0000FF');
    expect(hsvToHex({ h: 300, s: 1, v: 1 })).toBe('#FF00FF');
    expect(hsvToHex({ h: 360, s: 1, v: 1 })).toBe('#FF0000');
    expect(hsvToHex({ h: -60, s: 1, v: 1 })).toBe('#FF00FF');
    expect(hsvToRgb({ h: 0, s: 0, v: 0.5 })).toEqual({ r: 128, g: 128, b: 128 });
    expect(hueColour(120)).toBe('#00FF00');
  });

  it('round-trips every 8-bit step of a few colours through HSV', () => {
    for (const hex of [
      '#E8590C',
      '#1A2B3C',
      '#2F9E44',
      '#000000',
      '#FFFFFF',
      '#7F7F7F',
      '#C92A2A',
    ]) {
      const hsv = hexToHsv(hex);
      expect(hsv).not.toBeNull();
      if (hsv) expect(hsvToHex(hsv)).toBe(hex);
    }
  });

  it('keeps the hue hint for colours without a hue', () => {
    expect(hexToHsv('#808080', 210)?.h).toBe(210);
    expect(hexToHsv('#000000', 42)?.h).toBe(42);
    expect(hexToHsv('#FF0000', 210)?.h).toBe(0);
  });
});
