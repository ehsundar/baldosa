/**
 * Runtime configuration.
 *
 * The only build-time setting is `VITE_API_BASE_URL`. Everything else — the CDN base URL, grid
 * constants and limits — comes from `GET {api}/v1/config` at start-up (docs/06-api.md §2.1), so the
 * server stays the single source of truth.
 */
import type { components } from './gen/api';

export type ClientConfig = components['schemas']['ClientConfig'];
export type GridSettings = components['schemas']['GridSettings'];

export interface Env {
  readonly apiBaseUrl: string;
}

/** Local development default, matching `docs/10-development.md` §5. */
export const DEFAULT_API_BASE_URL = 'http://localhost:8080';

/** The subset of `import.meta.env` this module reads. */
export interface ConfigEnv {
  readonly VITE_API_BASE_URL?: string | undefined;
}

/** Pure resolver so defaults and normalisation can be unit tested. */
export function resolveEnv(env: ConfigEnv): Env {
  return { apiBaseUrl: normaliseBaseUrl(env.VITE_API_BASE_URL, DEFAULT_API_BASE_URL) };
}

/** Trims whitespace and trailing slashes; empty or missing values fall back to the default. */
export function normaliseBaseUrl(value: string | undefined, fallback: string): string {
  const trimmed = (value ?? '').trim().replace(/\/+$/, '');
  return trimmed === '' ? fallback : trimmed;
}

export const env: Env = resolveEnv(import.meta.env);

export class ConfigError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ConfigError';
  }
}

/** Fetches and checks `/v1/config`. `cdn_base_url` is normalised (no trailing slash). */
export async function loadClientConfig(
  fetchFn: typeof fetch,
  apiBaseUrl: string,
  signal?: AbortSignal,
): Promise<ClientConfig> {
  const res = await fetchFn(`${apiBaseUrl}/v1/config`, {
    headers: { Accept: 'application/json' },
    ...(signal ? { signal } : {}),
  });
  if (!res.ok) throw new ConfigError(`GET /v1/config failed with ${res.status}.`);
  return checkClientConfig(await res.json());
}

/** Minimal structural check of the fields the wall depends on. */
export function checkClientConfig(json: unknown): ClientConfig {
  if (typeof json !== 'object' || json === null) throw new ConfigError('Config is not an object.');
  const c = json as Partial<ClientConfig>;
  if (typeof c.cdn_base_url !== 'string' || c.cdn_base_url.trim() === '') {
    throw new ConfigError('Config has no cdn_base_url.');
  }
  const g = c.grid;
  const positiveInt = (v: unknown): boolean => Number.isInteger(v) && (v as number) > 0;
  const nonNegativeInt = (v: unknown): boolean => Number.isInteger(v) && (v as number) >= 0;
  if (
    !g ||
    !positiveInt(g.chunk_size) ||
    !Array.isArray(g.lod_thresholds_px) ||
    g.lod_thresholds_px.length === 0 ||
    !g.lod_thresholds_px.every(positiveInt) ||
    !nonNegativeInt(g.lod_hysteresis_percent) ||
    g.lod_hysteresis_percent >= 100 ||
    !positiveInt(g.zoom_out_floor_dp) ||
    !positiveInt(g.zoom_in_max_viewport_percent)
  ) {
    throw new ConfigError('Config grid settings are missing or invalid.');
  }
  // The response is untrusted JSON: read nested fields as `unknown` until checked.
  const limits: unknown = c.limits;
  if (typeof limits !== 'object' || limits === null) throw new ConfigError('Config has no limits.');
  const images: unknown = (limits as { images?: unknown }).images;
  // One image variant per image LOD level: variant_sizes_px[k] is drawn at L(k + 1) (docs/06-api.md §2.1).
  const sizes: unknown =
    typeof images === 'object' && images !== null
      ? (images as { variant_sizes_px?: unknown }).variant_sizes_px
      : undefined;
  if (
    !Array.isArray(sizes) ||
    sizes.length !== g.lod_thresholds_px.length ||
    !sizes.every(positiveInt) ||
    sizes.some((px, i) => i > 0 && (px as number) <= (sizes[i - 1] as number))
  ) {
    throw new ConfigError(
      'Config limits.images.variant_sizes_px must be increasing and match grid.lod_thresholds_px.',
    );
  }
  return { ...(c as ClientConfig), cdn_base_url: normaliseBaseUrl(c.cdn_base_url, '') };
}

/**
 * The web OAuth client id for Google sign-in (`auth.google_web_client_id`, docs/06-api.md §2.1), or
 * `null` when the server has none configured. Read defensively: older servers omit the block.
 */
export function googleWebClientId(config: ClientConfig): string | null {
  const auth: unknown = (config as { auth?: unknown }).auth;
  const id: unknown =
    typeof auth === 'object' && auth !== null
      ? (auth as { google_web_client_id?: unknown }).google_web_client_id
      : null;
  return typeof id === 'string' && id.trim() !== '' ? id.trim() : null;
}

/** Whether the server offers dev sign-in (`features.dev_auth`; local development only). */
export function devAuthEnabled(config: ClientConfig): boolean {
  const features: unknown = (config as { features?: unknown }).features;
  return (
    typeof features === 'object' &&
    features !== null &&
    (features as { dev_auth?: unknown }).dev_auth === true
  );
}
