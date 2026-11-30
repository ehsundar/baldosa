import { describe, expect, it } from 'vitest';
import { DEFAULT_API_BASE_URL, DEFAULT_CDN_BASE_URL, resolveConfig } from './config';

describe('resolveConfig', () => {
  it('falls back to local development defaults', () => {
    expect(resolveConfig({})).toEqual({
      apiBaseUrl: 'http://localhost:8080',
      cdnBaseUrl: 'http://localhost:9000/baldosa-public',
    });
  });

  it('treats blank values as missing', () => {
    const cfg = resolveConfig({ VITE_API_BASE_URL: '  ', VITE_CDN_BASE_URL: '' });
    expect(cfg.apiBaseUrl).toBe(DEFAULT_API_BASE_URL);
    expect(cfg.cdnBaseUrl).toBe(DEFAULT_CDN_BASE_URL);
  });

  it('uses provided values without trailing slashes', () => {
    const cfg = resolveConfig({
      VITE_API_BASE_URL: 'https://api.example.test/',
      VITE_CDN_BASE_URL: 'https://cdn.example.test//',
    });
    expect(cfg).toEqual({
      apiBaseUrl: 'https://api.example.test',
      cdnBaseUrl: 'https://cdn.example.test',
    });
  });
});
