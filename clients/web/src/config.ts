/**
 * Runtime configuration, resolved once from Vite's `import.meta.env` at build time.
 *
 * - `apiBaseUrl` — the Baldosa API (BUI screens, actions, sign-in). Never used for public reads.
 * - `cdnBaseUrl` — the public bucket: `world.json`, chunk and tile documents, images
 *   (process on write, read from the bucket — ADR-0011).
 */
export interface Config {
  readonly apiBaseUrl: string;
  readonly cdnBaseUrl: string;
}

/** Local development defaults, matching `docs/10-development.md` §5. */
export const DEFAULT_API_BASE_URL = 'http://localhost:8080';
export const DEFAULT_CDN_BASE_URL = 'http://localhost:9000/baldosa-public';

/** The subset of `import.meta.env` this module reads. */
export interface ConfigEnv {
  readonly VITE_API_BASE_URL?: string | undefined;
  readonly VITE_CDN_BASE_URL?: string | undefined;
}

/** Pure resolver so defaults and normalisation can be unit tested. */
export function resolveConfig(env: ConfigEnv): Config {
  return {
    apiBaseUrl: normaliseBaseUrl(env.VITE_API_BASE_URL, DEFAULT_API_BASE_URL),
    cdnBaseUrl: normaliseBaseUrl(env.VITE_CDN_BASE_URL, DEFAULT_CDN_BASE_URL),
  };
}

/** Trims whitespace and trailing slashes; empty or missing values fall back to the default. */
function normaliseBaseUrl(value: string | undefined, fallback: string): string {
  const trimmed = (value ?? '').trim().replace(/\/+$/, '');
  return trimmed === '' ? fallback : trimmed;
}

export const config: Config = resolveConfig(import.meta.env);
