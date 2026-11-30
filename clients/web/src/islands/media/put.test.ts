import { describe, expect, it } from 'vitest';
import { PutError, xhrPut, type XhrLike } from './put';

class FakeXhr implements XhrLike {
  method = '';
  url = '';
  readonly headers: Record<string, string> = {};
  body: Blob | null = null;
  status = 0;
  withCredentials = true;
  aborted = false;
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onabort: (() => void) | null = null;
  ontimeout: (() => void) | null = null;
  readonly upload: XhrLike['upload'] = { onprogress: null };

  open(method: string, url: string): void {
    this.method = method;
    this.url = url;
  }
  setRequestHeader(name: string, value: string): void {
    this.headers[name] = value;
  }
  send(body: Blob): void {
    this.body = body;
  }
  abort(): void {
    this.aborted = true;
    this.onabort?.();
  }
  respond(status: number): void {
    this.status = status;
    this.onload?.();
  }
}

const body = new Blob([new Uint8Array(100)], { type: 'image/png' });

describe('xhrPut', () => {
  it('PUTs the bytes with exactly the slot headers, no credentials, and reports progress', async () => {
    const xhr = new FakeXhr();
    const progress: [number, number][] = [];
    const done = xhrPut(() => xhr)({
      url: 'https://bucket.test/incoming/u1?X-Amz-Signature=abc',
      headers: { 'Content-Type': 'image/png', 'Content-Length': '100', 'x-amz-acl': 'private' },
      body,
      onProgress: (l, t) => progress.push([l, t]),
    });
    expect(xhr.method).toBe('PUT');
    expect(xhr.url).toBe('https://bucket.test/incoming/u1?X-Amz-Signature=abc');
    // `Content-Length` is set by the browser itself (scripts may not set it).
    expect(xhr.headers).toEqual({ 'Content-Type': 'image/png', 'x-amz-acl': 'private' });
    expect(xhr.withCredentials).toBe(false);
    expect(xhr.body).toBe(body);
    xhr.upload.onprogress?.({ loaded: 40, total: 100, lengthComputable: true });
    xhr.upload.onprogress?.({ loaded: 60, total: 0, lengthComputable: false });
    xhr.respond(200);
    await done;
    expect(progress).toEqual([
      [40, 100],
      [60, 100],
      [100, 100],
    ]);
  });

  it('rejects with the status on HTTP errors and 0 on network errors', async () => {
    const a = new FakeXhr();
    const p1 = xhrPut(() => a)({ url: 'https://b.test/x', headers: {}, body });
    a.respond(403);
    await expect(p1).rejects.toEqual(new PutError(403));
    const b = new FakeXhr();
    const p2 = xhrPut(() => b)({ url: 'https://b.test/x', headers: {}, body });
    b.onerror?.();
    await expect(p2).rejects.toMatchObject({ status: 0 });
  });

  it('aborts on signal', async () => {
    const xhr = new FakeXhr();
    const ctl = new AbortController();
    const p = xhrPut(() => xhr)({ url: 'https://b.test/x', headers: {}, body, signal: ctl.signal });
    ctl.abort();
    await expect(p).rejects.toMatchObject({ name: 'AbortError' });
    expect(xhr.aborted).toBe(true);
    const pre = new AbortController();
    pre.abort();
    await expect(
      xhrPut(() => new FakeXhr())({
        url: 'https://b.test/x',
        headers: {},
        body,
        signal: pre.signal,
      }),
    ).rejects.toMatchObject({ name: 'AbortError' });
  });
});
