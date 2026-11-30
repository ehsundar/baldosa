import { describe, expect, it, vi } from 'vitest';
import { ApiClient, DocumentError, HttpError } from '../../bui/api';
import { httpMediaApi, imageUrl, parseImageInfo, parseSubmitted, parseUploadSlot } from './api';

describe('media response parsing', () => {
  it('reads the upload slot', () => {
    const slot = parseUploadSlot({
      upload_id: 'u1',
      put_url: 'https://acc.r2.cloudflarestorage.com/baldosa-private/incoming/u1?X-Amz-Signature=x',
      headers: { 'Content-Type': 'image/jpeg', ignored: 3 },
      expires_at: '2026-11-30T12:15:00Z',
    });
    expect(slot).toEqual({
      uploadId: 'u1',
      putUrl: 'https://acc.r2.cloudflarestorage.com/baldosa-private/incoming/u1?X-Amz-Signature=x',
      headers: { 'Content-Type': 'image/jpeg' },
      expiresAt: Date.parse('2026-11-30T12:15:00Z'),
    });
    expect(
      parseUploadSlot({ upload_id: 'u', put_url: 'http://localhost:9000/p' }).expiresAt,
    ).toBeNull();
    expect(() => parseUploadSlot({ upload_id: 'u', put_url: 'javascript:alert(1)' })).toThrow(
      DocumentError,
    );
    expect(() => parseUploadSlot({ put_url: 'https://x.test' })).toThrow(DocumentError);
  });

  it('reads submitted and image documents', () => {
    expect(parseSubmitted({ image_id: 'i1', status: 'processing' })).toEqual({
      imageId: 'i1',
      status: 'processing',
    });
    expect(() => parseSubmitted({ image_id: 'i1', status: 'odd' })).toThrow(DocumentError);
    const info = parseImageInfo('i1', {
      status: 'ready',
      accent_color: '#e8590c',
      urls: {
        '64': 'https://cdn.test/i/i1/64.webp',
        '256': 'https://cdn.test/i/i1/256.webp',
        '1024': 'javascript:bad',
        big: 'https://cdn.test/x',
      },
    });
    expect(info.accent).toBe('#E8590C');
    expect([...info.urls.entries()]).toEqual([
      [64, 'https://cdn.test/i/i1/64.webp'],
      [256, 'https://cdn.test/i/i1/256.webp'],
    ]);
    expect(
      parseImageInfo('i1', { status: 'failed', failure_reason: 'Crop is too small' }),
    ).toMatchObject({
      status: 'failed',
      failureReason: 'Crop is too small',
      accent: null,
    });
  });

  it('picks the smallest variant large enough, else the CDN key', () => {
    const urls = new Map([
      [64, 'https://cdn.test/64'],
      [256, 'https://cdn.test/256'],
      [1024, 'https://cdn.test/1024'],
    ]);
    expect(imageUrl({ id: 'i', urls }, 144, 'https://cdn.test', [])).toBe('https://cdn.test/256');
    expect(imageUrl({ id: 'i', urls }, 4000, 'https://cdn.test', [])).toBe('https://cdn.test/1024');
    expect(imageUrl({ id: 'i 1', urls: new Map() }, 144, 'https://cdn.test', [64, 256, 1024])).toBe(
      'https://cdn.test/i/i%201/256.webp',
    );
    expect(imageUrl({ id: 'i', urls: new Map() }, 144, 'https://cdn.test', [])).toBeNull();
  });
});

describe('httpMediaApi', () => {
  it('calls the documented endpoints with the documented bodies', async () => {
    const calls: { url: string; init: RequestInit }[] = [];
    const fetchFn = vi.fn((url: string, init: RequestInit) => {
      calls.push({ url, init });
      const body = url.endsWith('/v1/media/uploads')
        ? { upload_id: 'u1', put_url: 'https://b.test/u1', headers: {}, expires_at: null }
        : url.includes('/v1/media/images/i1') && init.method === 'GET'
          ? { status: 'ready', accent_color: '#112233' }
          : { image_id: 'i2', status: 'processing' };
      return Promise.resolve(new Response(JSON.stringify(body), { status: 202 }));
    });
    const api = new ApiClient({
      apiBaseUrl: 'https://api.test',
      fetchFn: fetchFn as unknown as typeof fetch,
      islands: [],
    });
    const media = httpMediaApi(api);
    await media.createUpload('image/png', 1234);
    await media.completeUpload('u1', { x: 1.4, y: 2.6, size: 300 });
    await media.image('i1');
    await media.recrop('i1', { x: 0, y: 0, size: 256 });
    expect(calls.map((c) => `${c.init.method} ${c.url}`)).toEqual([
      'POST https://api.test/v1/media/uploads',
      'POST https://api.test/v1/media/uploads/u1/complete',
      'GET https://api.test/v1/media/images/i1',
      'POST https://api.test/v1/media/images/i1/recrop',
    ]);
    expect(calls.map((c) => c.init.body ?? null)).toEqual([
      JSON.stringify({ content_type: 'image/png', size_bytes: 1234 }),
      JSON.stringify({ crop: { x: 1, y: 3, size: 300 } }),
      null,
      JSON.stringify({ crop: { x: 0, y: 0, size: 256 } }),
    ]);
    const post = calls[0]?.init;
    expect(post?.credentials).toBe('include');
    expect((post?.headers as Record<string, string>)['X-Baldosa-Client']).toBe('web');
  });

  it('turns the data-API error shape into HttpError with the server message', async () => {
    const api = new ApiClient({
      apiBaseUrl: 'https://api.test',
      fetchFn: () =>
        Promise.resolve(
          new Response(
            JSON.stringify({
              error: { code: 'file_too_large', message: 'Up to 25 MB per picture.' },
            }),
            { status: 413 },
          ),
        ),
      islands: [],
    });
    const err = await httpMediaApi(api)
      .createUpload('image/jpeg', 30_000_000)
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(HttpError);
    expect(err).toMatchObject({
      status: 413,
      code: 'file_too_large',
      serverMessage: 'Up to 25 MB per picture.',
    });
  });
});
