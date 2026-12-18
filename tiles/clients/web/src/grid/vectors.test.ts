// @vitest-environment node
/**
 * Conformance gate: every case in `contracts/grid_vectors.json` (tiles/docs/grid-and-rendering.md §9).
 * Floats are compared bit for bit (`Object.is`, so even the sign of zero must match).
 */
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { formatDeepLink, parseDeepLink } from './deeplink';
import { lodThresholds, selectLod, type LodParams } from './lod';
import {
  cameraRecentre,
  canonical,
  chunkKey,
  chunkObjectKey,
  chunkOf,
  chunkTiles,
  clampScale,
  hitTest,
  parseChunkKey,
  visibleChunks,
  visibleTiles,
  wrap,
  zoomAt,
  zoomLimits,
  type Bounds,
  type Camera,
  type TileRange,
  type Viewport,
  type ZoomParams,
} from './math';

interface Case {
  input: Record<string, unknown>;
  expected: unknown;
}

interface VectorFile {
  schema: number;
  params: { chunk_size: number };
  cases: Record<string, Case[]>;
}

const file = JSON.parse(
  readFileSync(new URL('../../../../contracts/grid_vectors.json', import.meta.url), 'utf8'),
) as VectorFile;
const CHUNK = file.params.chunk_size;

/** Deep equality where every number must be identical (`Object.is`), not merely close. */
function bitEqual(actual: unknown, expected: unknown, path = '$'): string | null {
  if (typeof expected === 'number') {
    return typeof actual === 'number' && Object.is(actual, expected)
      ? null
      : `${path}: expected ${String(expected)}, got ${String(actual)}`;
  }
  if (expected === null || typeof expected !== 'object') {
    return actual === expected
      ? null
      : `${path}: expected ${String(expected)}, got ${String(actual)}`;
  }
  if (Array.isArray(expected)) {
    if (!Array.isArray(actual) || actual.length !== expected.length) {
      return `${path}: expected array of ${expected.length}`;
    }
    for (let i = 0; i < expected.length; i++) {
      const err = bitEqual(actual[i], expected[i], `${path}[${i}]`);
      if (err) return err;
    }
    return null;
  }
  if (actual === null || typeof actual !== 'object') return `${path}: expected object`;
  const a = actual as Record<string, unknown>;
  const e = expected as Record<string, unknown>;
  const keys = new Set([...Object.keys(a), ...Object.keys(e)]);
  for (const key of keys) {
    const err = bitEqual(a[key], e[key], `${path}.${key}`);
    if (err) return err;
  }
  return null;
}

type Runner = (input: Record<string, unknown>) => unknown;

const runners: Record<string, Runner> = {
  wrap: (i) => wrap(i.v as number, i.min as number, i.size as number),
  canonical: (i) => canonical(i.bounds as Bounds, i.x as number, i.y as number),
  chunk_of: (i) => chunkOf(i.x as number, i.y as number, CHUNK),
  chunk_key: (i) => {
    const cx = i.cx as number;
    const cy = i.cy as number;
    return {
      key: chunkKey(cx, cy),
      object_key: chunkObjectKey(cx, cy, i.version as number),
      tiles: chunkTiles(cx, cy, CHUNK),
    };
  },
  chunk_key_parse: (i) => parseChunkKey(i.key as string),
  visible_tiles: (i) => visibleTiles(i.camera as Camera, i.viewport as Viewport),
  visible_chunks: (i) => visibleChunks(i.bounds as Bounds, i.tiles as TileRange, CHUNK),
  hit_test: (i) =>
    hitTest(
      i.bounds as Bounds,
      i.camera as Camera,
      i.viewport as Viewport,
      i.screen_x as number,
      i.screen_y as number,
    ),
  zoom_at: (i) =>
    zoomAt(
      i.camera as Camera,
      i.viewport as Viewport,
      i.focal_x as number,
      i.focal_y as number,
      i.scale as number,
    ),
  zoom_limits: (i) => {
    const limits = zoomLimits(i.bounds as Bounds, i.viewport as Viewport, i.params as ZoomParams);
    return { ...limits, clamped: (i.scales as number[]).map((s) => clampScale(s, limits)) };
  },
  camera_recentre: (i) => cameraRecentre(i.bounds as Bounds, i.camera as Camera),
  lod_thresholds: (i) => lodThresholds(i.params as LodParams),
  lod: (i) => {
    const params = i.params as LodParams;
    return selectLod(params, lodThresholds(params), i.p as number, i.current as number | null);
  },
  lod_sequence: (i) => {
    const params = i.params as LodParams;
    const bands = lodThresholds(params);
    let current: number | null = null;
    return (i.p as number[]).map((p) => (current = selectLod(params, bands, p, current)));
  },
  deep_link_parse: (i) => parseDeepLink(i.path as string),
  deep_link_format: (i) =>
    formatDeepLink(i.x as number, i.y as number, (i.zoom_dp as number | null) ?? null),
};

describe('grid_vectors.json', () => {
  it('is schema 1 and every group has a runner', () => {
    expect(file.schema).toBe(1);
    expect(Object.keys(file.cases).sort()).toEqual(Object.keys(runners).sort());
  });

  for (const [group, cases] of Object.entries(file.cases)) {
    it(`${group}: all ${cases.length} cases match bit for bit`, () => {
      const run = runners[group];
      expect(run, `no runner for ${group}`).toBeDefined();
      if (!run) return;
      const failures: string[] = [];
      cases.forEach((c, index) => {
        const err = bitEqual(run(c.input), c.expected);
        if (err) failures.push(`#${index} ${JSON.stringify(c.input)} → ${err}`);
      });
      expect(failures).toEqual([]);
    });
  }
});
