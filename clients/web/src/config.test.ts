import { describe, expect, it } from 'vitest';
import {
  ConfigError,
  DEFAULT_API_BASE_URL,
  checkClientConfig,
  loadClientConfig,
  resolveEnv,
} from './config';
import { FIXTURE_CONFIG } from './grid/fixture';

describe('resolveEnv', () => {
  it('falls back to the API behind the gateway', () => {
    expect(resolveEnv({})).toEqual({ apiBaseUrl: '/baldosa/api' });
  });

  it('treats blank values as missing', () => {
    expect(resolveEnv({ VITE_API_BASE_URL: '  ' }).apiBaseUrl).toBe(DEFAULT_API_BASE_URL);
  });

  it('strips trailing slashes', () => {
    expect(resolveEnv({ VITE_API_BASE_URL: 'https://api.example.test//' }).apiBaseUrl).toBe(
      'https://api.example.test',
    );
  });
});

describe('loadClientConfig', () => {
  it('reads /v1/config from the API and normalises cdn_base_url', async () => {
    const seen: string[] = [];
    const fetchFn = ((url: string) => {
      seen.push(url);
      return Promise.resolve(
        new Response(
          JSON.stringify({ ...FIXTURE_CONFIG, cdn_base_url: 'https://cdn.example.test/' }),
        ),
      );
    }) as typeof fetch;
    const cfg = await loadClientConfig(fetchFn, 'https://api.example.test');
    expect(seen).toEqual(['https://api.example.test/v1/config']);
    expect(cfg.cdn_base_url).toBe('https://cdn.example.test');
    expect(cfg.grid.lod_thresholds_px).toEqual([24, 96, 384]);
  });

  it('fails on HTTP errors', async () => {
    const fetchFn = (() => Promise.resolve(new Response('nope', { status: 503 }))) as typeof fetch;
    await expect(loadClientConfig(fetchFn, 'https://api.example.test')).rejects.toBeInstanceOf(
      ConfigError,
    );
  });

  it('rejects configs without a CDN or with broken grid settings', () => {
    expect(() => checkClientConfig({ ...FIXTURE_CONFIG, cdn_base_url: '' })).toThrow(ConfigError);
    expect(() =>
      checkClientConfig({ ...FIXTURE_CONFIG, grid: { ...FIXTURE_CONFIG.grid, chunk_size: 0 } }),
    ).toThrow(ConfigError);
    expect(() =>
      checkClientConfig({
        ...FIXTURE_CONFIG,
        grid: { ...FIXTURE_CONFIG.grid, lod_hysteresis_percent: 100 },
      }),
    ).toThrow(ConfigError);
  });

  it('requires one increasing image variant size per LOD threshold', () => {
    const withSizes = (variant_sizes_px: unknown): unknown => ({
      ...FIXTURE_CONFIG,
      limits: {
        ...FIXTURE_CONFIG.limits,
        images: { ...FIXTURE_CONFIG.limits.images, variant_sizes_px },
      },
    });
    expect(checkClientConfig(withSizes([32, 128, 512])).limits.images.variant_sizes_px).toEqual([
      32, 128, 512,
    ]);
    for (const bad of [
      undefined,
      [],
      [64, 256],
      [64, 256, 1024, 2048],
      [256, 64, 1024],
      [0, 1, 2],
    ]) {
      expect(() => checkClientConfig(withSizes(bad))).toThrow(ConfigError);
    }
  });
});
