import { afterEach, describe, expect, it } from 'vitest';
import { allowConfiguredCdn, safeMediaUrl } from './values';

describe('safeMediaUrl', () => {
  afterEach(() => {
    allowConfiguredCdn('https://cdn.example.test');
  });

  it('allows https and plain http on local hosts only', () => {
    expect(safeMediaUrl('https://cdn.example.test/i/a/64.webp')).toBe(
      'https://cdn.example.test/i/a/64.webp',
    );
    expect(safeMediaUrl('http://localhost:9000/x.webp')).toBe('http://localhost:9000/x.webp');
    expect(safeMediaUrl('http://192.168.1.26:9000/x.webp')).toBeNull();
    expect(safeMediaUrl('javascript:alert(1)')).toBeNull();
    expect(safeMediaUrl(42)).toBeNull();
  });

  it('allows plain http from the configured http CDN host, and only that host and port', () => {
    allowConfiguredCdn('http://192.168.1.26:9000/baldosa-public');
    expect(safeMediaUrl('http://192.168.1.26:9000/baldosa-public/i/a/64.webp')).toBe(
      'http://192.168.1.26:9000/baldosa-public/i/a/64.webp',
    );
    expect(safeMediaUrl('http://192.168.1.26:8080/x.webp')).toBeNull();
    expect(safeMediaUrl('http://evil.example.test/x.webp')).toBeNull();
  });

  it('does not widen anything for an https CDN', () => {
    allowConfiguredCdn('https://cdn.example.test');
    expect(safeMediaUrl('http://cdn.example.test/x.webp')).toBeNull();
  });
});
