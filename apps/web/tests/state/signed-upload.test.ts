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

const problem = (status: number, more: Record<string, unknown> = {}): Response =>
  new Response(JSON.stringify({ status, ...more }), {
    status,
    headers: { 'Content-Type': 'application/problem+json' },
  });

/** A bucket that takes every `PUT`. */
const taking = (): Response => new Response(null, { status: 200, headers: { ETag: '"e"' } });

const notes = (): File => new File(['hello'], 'notes.txt', { type: 'text/plain' });

/**
 * The server, and a bucket that takes the `PUT` it signed: what each was asked. The
 * commit is answered by `commit` (which may throw, as a request that met no answer),
 * or with the file. The first `noRoom` openings are refused for room.
 */
function servers(
  signedUploads: boolean,
  bucket: (call: Call) => Response,
  commit: () => Response = () => json({ fileId: 'f1.txt', name: 'notes.txt' }),
  noRoom = 0,
): Call[] {
  const calls: Call[] = [];
  let refusals = noRoom;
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
      refusals -= 1;
      if (refusals >= 0) return problem(429, { reason: 'too_many_uploads', retryAfter: 3 });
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
    if (call.method === 'POST' && url.endsWith('/signed-uploads/su1/commit')) return commit();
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

  it('a PUT the bucket answers 429 is sent again, and the 412 after it is the file there', async () => {
    vi.useFakeTimers();
    // R2 takes one write of a key a second: a PUT sent again at once may meet a 429.
    const answers = [429, 412];
    const calls = servers(true, () => new Response(null, { status: answers.shift() ?? 500 }));
    const uploading = serverBackend('').upload('b1', notes());
    await vi.advanceTimersByTimeAsync(10_000);
    await expect(uploading).resolves.toMatchObject({ fileId: 'f1.txt' });
    expect(calls.filter((c) => c.method === 'PUT')).toHaveLength(2);
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false);
  });

  it('a commit that fails for a moment is sent again as it was, and nothing sent is given up', async () => {
    vi.useFakeTimers();
    const answers = [
      (): Response => problem(500),
      (): Response => {
        throw new TypeError('Failed to fetch');
      },
      (): Response => problem(429, { reason: 'uploads_busy', retryAfter: 5 }),
      (): Response => problem(503),
    ];
    const calls = servers(true, taking, () =>
      (answers.shift() ?? ((): Response => json({ fileId: 'f1.txt', name: 'notes.txt' })))(),
    );
    const uploading = serverBackend('').upload('b1', notes());
    await vi.advanceTimersByTimeAsync(60_000);
    await expect(uploading).resolves.toMatchObject({ fileId: 'f1.txt' });
    const commits = calls.filter((c) => c.url.endsWith('/commit'));
    expect(commits.map((c) => JSON.stringify(c.json))).toEqual(Array(5).fill('{"etags":[]}'));
    expect(calls.filter((c) => c.method === 'PUT')).toHaveLength(1);
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false);
  });

  it('a commit refused for good gives the upload up; one that may yet make the file does not', async () => {
    vi.useFakeTimers();
    const refused = servers(true, taking, () => problem(409));
    const first = serverBackend('')
      .upload('b1', notes())
      .catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(await first).toMatchObject({ status: 409 });
    expect(refused.filter((c) => c.url.endsWith('/commit'))).toHaveLength(1);
    expect(refused.at(-1)).toMatchObject({ method: 'DELETE' });

    const failing = servers(true, taking, () => problem(503, { retryAfter: 30 }));
    const second = serverBackend('')
      .upload('b1', notes())
      .catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(await second).toMatchObject({ status: 503 });
    // Sent again every half minute for three minutes, and then left to the server.
    expect(failing.filter((c) => c.url.endsWith('/commit'))).toHaveLength(7);
    expect(failing.some((c) => c.method === 'DELETE')).toBe(false);
  });

  it('only the opening waits for room: a commit refused to the end opens no second upload', async () => {
    vi.useFakeTimers();
    const opens = (calls: Call[]): Call[] =>
      calls.filter((c) => c.method === 'POST' && c.url.endsWith('/signed-uploads'));
    const waited = servers(true, taking, undefined, 2);
    const first = serverBackend('').upload('b1', notes());
    await vi.advanceTimersByTimeAsync(60_000);
    await expect(first).resolves.toMatchObject({ fileId: 'f1.txt' });
    expect(opens(waited)).toHaveLength(3);
    expect(waited.filter((c) => c.method === 'PUT')).toHaveLength(1);

    const busy = servers(true, taking, () =>
      problem(429, { reason: 'uploads_busy', retryAfter: 5 }),
    );
    const second = serverBackend('')
      .upload('b1', notes())
      .catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(await second).toMatchObject({ status: 429, reason: 'uploads_busy' });
    // The file may yet be made of the first: a second would make it twice.
    expect(opens(busy)).toHaveLength(1);
    expect(busy.filter((c) => c.method === 'PUT')).toHaveLength(1);
    expect(busy.some((c) => c.method === 'DELETE')).toBe(false);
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

  it('given up while the request is under way, it is not waited for or sent again', async () => {
    vi.useFakeTimers();
    let tries = 0;
    const stop = new AbortController();
    const given = new Error('given up');
    const heard = vi.spyOn(stop.signal, 'addEventListener');
    const sent = whenThereIsRoom(() => {
      tries += 1;
      // The reader gives up before the refusal arrives.
      stop.abort(given);
      return Promise.reject(new BackendError(429, { reason: 'too_many_uploads', retryAfter: 2 }));
    }, stop.signal).catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(0);
    await expect(sent).resolves.toBe(given);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(tries).toBe(1);
    expect(heard).not.toHaveBeenCalled();
  });

  it('leaves no listener on the signal once a wait is over', async () => {
    vi.useFakeTimers();
    const stop = new AbortController();
    const heard = vi.spyOn(stop.signal, 'addEventListener');
    const forgotten = vi.spyOn(stop.signal, 'removeEventListener');
    let tries = 0;
    const sent = whenThereIsRoom(() => {
      tries += 1;
      return tries < 4
        ? Promise.reject(new BackendError(429, { reason: 'uploads_busy', retryAfter: 1 }))
        : Promise.resolve('sent');
    }, stop.signal);
    await vi.advanceTimersByTimeAsync(60_000);
    await expect(sent).resolves.toBe('sent');
    expect(heard).toHaveBeenCalledTimes(3);
    expect(forgotten.mock.calls.map(([, listener]) => listener)).toEqual(
      heard.mock.calls.map(([, listener]) => listener),
    );
  });

  it('counts what the server takes to answer against the time it waits for', async () => {
    vi.useFakeTimers();
    let tries = 0;
    const refusal = new BackendError(429, { reason: 'server_uploads_pending', retryAfter: 1 });
    const slow = (): Promise<string> => {
      tries += 1;
      return new Promise((_, reject) => {
        setTimeout(() => {
          reject(refusal);
        }, 20_000);
      });
    };
    const sent = whenThereIsRoom(slow, undefined, 25_000).catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(120_000);
    await expect(sent).resolves.toBe(refusal);
    // Refused at 20 s and, sent again at 22 s, at 42 s: past the 25 s it waits for.
    expect(tries).toBe(2);
  });

  it('waits as long as Retry-After asks, and not at all when that is longer than is left', async () => {
    vi.useFakeTimers();
    let tries = 0;
    const asking = (retryAfter: number) => (): Promise<string> => {
      tries += 1;
      return tries === 1
        ? Promise.reject(new BackendError(429, { reason: 'uploads_busy', retryAfter }))
        : Promise.resolve('sent');
    };
    const sent = whenThereIsRoom(asking(45), undefined);
    await vi.advanceTimersByTimeAsync(44_999);
    expect(tries).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(sent).resolves.toBe('sent');

    tries = 0;
    const refused = whenThereIsRoom(asking(200), undefined).catch((caught: unknown) => caught);
    await vi.advanceTimersByTimeAsync(0);
    expect(await refused).toMatchObject({ status: 429, retryAfter: 200 });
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
