import { describe, expect, it } from 'vitest';
import {
  checkDimensions,
  checkFile,
  contentTypeOf,
  formatBytes,
  formatTypes,
  sniffImageType,
  type ImageRules,
} from './validate';

/** The documented `[limits.images]` defaults (tiles/docs/limits.md §2). */
const rules: ImageRules = {
  acceptedTypes: ['image/jpeg', 'image/png', 'image/webp'],
  maxBytes: 26_214_400,
  minCropPx: 256,
  maxSidePx: 12_000,
  maxMegapixels: 60,
};

const file = (name: string, type: string, size: number) => ({ name, type, size });

describe('file checks', () => {
  it('formats caps the way the limits are written', () => {
    expect(formatBytes(26_214_400)).toBe('25 MB');
    expect(formatBytes(1_572_864)).toBe('1.5 MB');
    expect(formatBytes(2048)).toBe('2 KB');
    expect(formatBytes(1000)).toBe('1000 bytes');
    expect(formatTypes(rules.acceptedTypes)).toBe('JPEG, PNG or WebP');
    expect(formatTypes(['image/png'])).toBe('PNG');
  });

  it('sniffs JPEG, PNG and WebP magic bytes', () => {
    expect(sniffImageType(new Uint8Array([0xff, 0xd8, 0xff, 0xe0]))).toBe('image/jpeg');
    expect(sniffImageType(new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]))).toBe(
      'image/png',
    );
    const webp = new TextEncoder().encode('RIFF\0\0\0\0WEBPVP8 ');
    expect(sniffImageType(webp)).toBe('image/webp');
    expect(sniffImageType(new TextEncoder().encode('GIF89a'))).toBeNull();
    expect(sniffImageType(new Uint8Array([]))).toBeNull();
  });

  it('prefers the sniffed type over the declared one', () => {
    expect(contentTypeOf(file('a.jpg', '', 10), 'image/jpeg')).toBe('image/jpeg');
    expect(contentTypeOf(file('a.png', 'image/png', 10), null)).toBe('image/png');
  });

  it('accepts files within the caps', () => {
    expect(checkFile(file('a.jpg', 'image/jpeg', 5_000_000), 'image/jpeg', rules)).toBeNull();
    expect(checkFile(file('a.jpg', 'image/jpeg', 26_214_400), 'image/jpeg', rules)).toBeNull();
  });

  it('names the cap when refusing', () => {
    expect(checkFile(file('a.gif', 'image/gif', 10), 'image/gif', rules)).toBe(
      "This file isn't a supported picture. Use JPEG, PNG or WebP.",
    );
    expect(checkFile(file('IMG_1.HEIC', '', 10), '', rules)).toMatch(
      /^HEIC pictures are not supported/u,
    );
    expect(checkFile(file('a.jpg', 'image/jpeg', 26_214_401), 'image/jpeg', rules)).toBe(
      'This picture is too large. Up to 25 MB per picture.',
    );
    expect(checkFile(file('a.jpg', 'image/jpeg', 0), 'image/jpeg', rules)).toBe(
      'This file is empty.',
    );
  });
});

describe('dimension checks', () => {
  it('accepts ordinary photos as they are', () => {
    expect(checkDimensions(4032, 3024, rules)).toEqual({
      ok: true,
      scale: 1,
      width: 4032,
      height: 3024,
    });
  });

  it('refuses pictures too small for the minimum crop', () => {
    const r = checkDimensions(1000, 255, rules);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.message).toContain('at least 256 px');
    expect(checkDimensions(0, 0, rules).ok).toBe(false);
  });

  it('downscales over the side cap, never upscales', () => {
    const r = checkDimensions(16_000, 4_000, rules);
    expect(r).toMatchObject({ ok: true, width: 12_000, height: 3_000 });
    if (r.ok) expect(r.scale).toBeCloseTo(0.75);
  });

  it('downscales over the megapixel cap', () => {
    const r = checkDimensions(10_000, 8_000, rules); // 80 MP
    expect(r.ok).toBe(true);
    if (r.ok) {
      expect(r.width * r.height).toBeLessThanOrEqual(60_000_000);
      expect(r.width / r.height).toBeCloseTo(10 / 8, 2);
      expect(r.scale).toBeLessThan(1);
    }
  });

  it('refuses when downscaling would fall below the minimum crop', () => {
    expect(checkDimensions(100_000, 300, rules).ok).toBe(false);
  });

  it('skips caps it does not know', () => {
    expect(
      checkDimensions(20_000, 20_000, { ...rules, maxSidePx: null, maxMegapixels: null }),
    ).toMatchObject({
      ok: true,
      scale: 1,
    });
  });
});
