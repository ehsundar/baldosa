/** Local hosts whose plain-`http` media is allowed (local MinIO, bui/docs/server-driven-ui.md §10). */
const LOCAL_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]']);

/** A media URL safe to load: `https`, or `http` on a local host. Anything else is dropped. */
export function safeMediaUrl(url: unknown): string | null {
  if (typeof url !== 'string') return null;
  try {
    const u = new URL(url);
    if (u.protocol === 'https:') return u.href;
    if (u.protocol === 'http:' && LOCAL_HOSTS.has(u.hostname)) return u.href;
  } catch {
    // fall through
  }
  return null;
}

const ALLOWED_URL_SCHEMES = new Set(['https:', 'mailto:', 'tel:']);

/** An allow-listed `open_url` / `share` target (`https`, `mailto`, `tel`), else `null`. */
export function allowedUrl(url: unknown): URL | null {
  if (typeof url !== 'string') return null;
  try {
    const u = new URL(url);
    return ALLOWED_URL_SCHEMES.has(u.protocol) ? u : null;
  } catch {
    return null;
  }
}
