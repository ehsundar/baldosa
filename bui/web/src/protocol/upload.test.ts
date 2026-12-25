import { describe, expect, it, vi } from 'vitest';
import { uploadPicture, type ApiRequest } from './upload';

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });
const file = new File(['x'.repeat(10)], 'cat.png', { type: 'image/png' });

describe('uploadPicture', () => {
  it('asks for a slot, sends the file to storage without the token, and waits until it is ready', async () => {
    const answers: Record<string, Response[]> = {
      '/v1/media/uploads': [
        json(201, { upload_id: 'u1', put_url: 'https://store.test/u1', headers: { a: 'b' } }),
      ],
      '/v1/media/uploads/u1/complete': [json(202, { image_id: 'i1', status: 'processing' })],
      '/v1/media/images/i1': [
        json(200, { status: 'processing' }),
        json(200, {
          status: 'ready',
          urls: { '800': 'https://cdn.test/800.webp', '1600': 'https://cdn.test/1600.webp' },
        }),
      ],
    };
    const request = vi.fn<ApiRequest>((path) =>
      Promise.resolve(answers[path]?.shift() ?? json(404, {})),
    );
    const put = vi.fn<typeof fetch>(() => Promise.resolve(new Response(null, { status: 200 })));
    const url = await uploadPicture(request, '/v1/media', file, { put, pollMs: 1 });
    expect(url).toBe('https://cdn.test/1600.webp');
    expect(put).toHaveBeenCalledWith('https://store.test/u1', {
      method: 'PUT',
      headers: { a: 'b' },
      body: file,
    });
    expect(request.mock.calls[0]?.[1]?.body).toEqual({ content_type: 'image/png', size_bytes: 10 });
    expect(request.mock.calls[1]?.[1]?.body).toEqual({ shape: 'original' });
  });

  it("says the server's reason", async () => {
    const request: ApiRequest = () =>
      Promise.resolve(json(409, { error: { code: 'limit_reached', message: 'Up to 200 a day.' } }));
    await expect(uploadPicture(request, '/v1/media', file)).rejects.toThrow('Up to 200 a day.');
    await expect(uploadPicture(request, 'https://evil.test', file)).rejects.toThrow();
  });
});
