/**
 * Signed uploads against a stand-in for `fetch`: the client sends a file to the
 * bucket itself when the server says `signedUploads`, and through TUS when it
 * does not; it waits for room the server has not; and no signature of a URL
 * reaches what an error says.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { serverBackend } from './support.ts';
import { whenThereIsRoom } from '$lib/api/upload-slot.ts';
import { withoutSignatures } from '$lib/logic/signed-urls.ts';
import { BackendError } from '$lib/state/backend.ts';

interface Call {
  method: string;
  url: string;
  size: number | undefined;
  headers: Record<string, string>;
  json: unknown;
  credentials: RequestCredentials | undefined;
}

const SIGNED =
  'https://bucket.example/fvoci/blobs/b?X-Amz-Algorithm=AWS4-HMAC-SHA256' +
  '&X-Amz-Credential=AKIDSECRETKEY%2F20261210%2Fauto%2Fs3%2Faws4_request' +
  '&X-Amz-Signature=0123456789abcdef';

const json = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

/** The server, and a bucket that takes the `PUT` it signed: what each was asked. */
function servers(signedUploads: boolean, bucket: (call: Call) => Response): Call[] {
  const calls: Call[] = [];
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const call: Call = {
      method: init.method ?? 'GET',
      url,
      size: init.body instanceof Blob ? init.body.size : undefined,
      headers: (init.headers ?? {}) as Record<string, string>,
      json: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
      credentials: init.credentials,
    };
    calls.push(call);
    if (url.startsWith('https://bucket.example/')) return bucket(call);
    if (url.endsWith('/client-config')) {
      return json({ maxFileBytes: 50 * 1024 * 1024, signedUploads });
    }
    if (call.method === 'POST' && url.endsWith('/signed-uploads')) {
      return json(
        {
          id: 'su1',
          contentType: 'text/plain',
          partSize: 10 * 1024 * 1024,
          partCount: 1,
          expiresAt: Date.now() + 3_600_000,
          put: {
            partNumber: 0,
            url: SIGNED,
            headers: { 'Content-Type': 'text/plain', 'If-None-Match': '*' },
            expiresAt: Date.now() + 300_000,
          },
        },
        201,
      );
    }
    if (call.method === 'POST' && url.endsWith('/signed-uploads/su1/commit')) {
      return json({ fileId: 'f1.txt', name: 'notes.txt' });
    }
    if (call.method === 'POST' && url.endsWith('/uploads')) {
      return new Response(null, {
        status: 201,
        headers: { 'Fvoci-Upload-Id': 'up1', 'Upload-Offset': '0' },
      });
    }
    if (call.method === 'PATCH' && url.endsWith('/uploads/up1')) {
      return new Response(null, {
        status: 204,
        headers: { 'Upload-Offset': String(call.size ?? 0), 'Fvoci-File-Id': 'f1.txt' },
      });
    }
    return json({ status: 404, detail: 'no such route' }, 404);
  });
  return calls;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('signed uploads', () => {
  it('the client takes tus when signed uploads are off', async () => {
    const calls = servers(false, () => new Response(null, { status: 500 }));
    const uploaded = await serverBackend('').upload(
      'b1',
      new File(['hello'], 'notes.txt', { type: 'text/plain' }),
    );
    expect(uploaded.fileId).toBe('f1.txt');
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      'GET /api/v1/client-config',
      'POST /api/v1/w/w1/uploads',
      'PATCH /api/v1/w/w1/uploads/up1',
    ]);
  });

  it('a file goes to the bucket on the signed PUT, without cookies, then is committed', async () => {
    const calls = servers(
      true,
      () => new Response(null, { status: 200, headers: { ETag: '"e"' } }),
    );
    const uploaded = await serverBackend('').upload(
      'b1',
      new File(['hello'], 'notes.txt', { type: 'text/plain' }),
    );
    expect(uploaded).toEqual({
      fileId: 'f1.txt',
      name: 'notes.txt',
      size: 5,
      contentType: 'text/plain',
    });
    expect(calls.map((c) => c.method)).toEqual(['GET', 'POST', 'PUT', 'POST']);
    expect(calls[1]?.json).toEqual({
      containerId: 'b1',
      name: 'notes.txt',
      size: 5,
      contentType: 'text/plain',
    });
    const put = calls[2];
    expect(put?.url).toBe(SIGNED);
    expect(put?.credentials).toBe('omit');
    expect(put?.size).toBe(5);
    expect(put?.headers).toEqual({ 'Content-Type': 'text/plain', 'If-None-Match': '*' });
    expect(calls[3]?.json).toEqual({ etags: [] });
  });

  it('a file the bucket refuses fails with no word of the URL, and the upload is given up', async () => {
    const calls = servers(
      true,
      () =>
        new Response(`<Error><Code>SignatureDoesNotMatch</Code>${SIGNED}</Error>`, { status: 400 }),
    );
    const error = await serverBackend('')
      .upload('b1', new File(['hello'], 'notes.txt', { type: 'text/plain' }))
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(BackendError);
    const said = `${String(error)} ${JSON.stringify(error)}`;
    expect(said).not.toContain('X-Amz-Signature=0123');
    expect(said).not.toContain('AKIDSECRETKEY');
    await vi.waitFor(() => {
      expect(calls.at(-1)).toMatchObject({
        method: 'DELETE',
        url: '/api/v1/w/w1/signed-uploads/su1',
      });
    });
  });

  it('what is shown of an error never carries the signature or the key of a signed URL', () => {
    expect(withoutSignatures(`PUT ${SIGNED} failed`)).toBe(
      'PUT https://bucket.example/fvoci/blobs/b?X-Amz-Algorithm=AWS4-HMAC-SHA256' +
        '&X-Amz-Credential=<redacted>&X-Amz-Signature=<redacted> failed',
    );
    expect(new BackendError(500, { detail: `sending ${SIGNED}` }).message).not.toContain('0123');
  });
});

describe('an upload the server has no room for', () => {
  it('waits as Retry-After says, longer each time, and is sent again', async () => {
    vi.useFakeTimers();
    let tries = 0;
    const send = (): Promise<string> => {
      tries += 1;
      return tries < 3
        ? Promise.reject(new BackendError(429, { reason: 'too_many_uploads', retryAfter: 1 }))
        : Promise.resolve('sent');
    };
    const sent = whenThereIsRoom(send, undefined);
    await vi.advanceTimersByTimeAsync(1_999);
    expect(tries).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(tries).toBe(2);
    await vi.advanceTimersByTimeAsync(4_000);
    await expect(sent).resolves.toBe('sent');
  });

  it('fails with the refusal once the time it waits for is up', async () => {
    vi.useFakeTimers();
    let tries = 0;
    const refusal = new BackendError(429, { reason: 'server_uploads_pending', retryAfter: 10 });
    const sent = whenThereIsRoom(
      () => {
        tries += 1;
        return Promise.reject(refusal);
      },
      undefined,
      25_000,
    ).catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(60_000);
    await expect(sent).resolves.toBe(refusal);
    expect(tries).toBe(3);
  });

  it('a wait for room ends at once when the upload is given up', async () => {
    vi.useFakeTimers();
    let tries = 0;
    const stop = new AbortController();
    const given = new Error('given up');
    const sent = whenThereIsRoom(() => {
      tries += 1;
      return Promise.reject(new BackendError(429, { reason: 'too_many_uploads', retryAfter: 20 }));
    }, stop.signal).catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(1_000);
    stop.abort(given);
    await expect(sent).resolves.toBe(given);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(tries).toBe(1);
  });

  it('a refusal other than for room fails at once', async () => {
    const refusal = new BackendError(413, { reason: 'file_too_large' });
    let tries = 0;
    await expect(
      whenThereIsRoom(() => {
        tries += 1;
        return Promise.reject(refusal);
      }, undefined),
    ).rejects.toBe(refusal);
    expect(tries).toBe(1);
  });
});
