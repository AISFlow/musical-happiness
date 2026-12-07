/**
 * TUS v1.0.0 resumable uploads against a stand-in for `fetch`: creation,
 * 10 MiB PATCH slices with SHA-256 `Upload-Checksum`, `HEAD` offset recovery
 * after transient network drops, `DELETE` termination on abort, and limits.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { serverBackend } from './support.ts';
import { Http } from '$lib/api/http.ts';
import { TUS_RESUMABLE, tusChecksum, uploadInParts } from '$lib/api/upload.ts';
import { isBackendError } from '$lib/state/backend.ts';

interface Call {
  method: string;
  url: string;
  size: number | undefined;
  headers: Record<string, string>;
  json: unknown;
}

function decodeMeta(raw: string | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  if (!raw) return out;
  const decoder = new TextDecoder();
  for (const part of raw.split(',')) {
    const [k, v] = part.trim().split(' ');
    if (!k || !v) continue;
    const bin = atob(v);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
    out[k] = decoder.decode(bytes);
  }
  return out;
}

function encodeB64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let bin = '';
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin);
}

/**
 * Stand-in TUS v1.0.0 server tracking `offset` per upload session.
 */
function tusServer(
  options: {
    maxFileBytes?: number;
    failPatch?: (offset: number, attempt: number) => number | undefined;
    failHead?: (attempt: number) => number | undefined;
    /** Simulate a PATCH that committed on the server before the network dropped. */
    commitBeforeDropAt?: number;
    kept?: string;
  } = {},
): Call[] {
  const calls: Call[] = [];
  const attempts = new Map<number, number>();
  let headAttempts = 0;
  let totalSize = 0;
  let serverOffset = 0;
  let storedName = 'notes.txt';

  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    const method = init.method ?? 'GET';
    init.signal?.throwIfAborted();
    const headers = (init.headers ?? {}) as Record<string, string>;
    calls.push({
      method,
      url,
      size: init.body instanceof Blob ? init.body.size : undefined,
      headers,
      json: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
    });
    const problem = (status: number, name: string, detail: string, reason?: string): Response =>
      new Response(
        JSON.stringify({ type: `/problems/${name}`, title: name, status, detail, reason }),
        {
          status,
          headers: { 'Content-Type': 'application/problem+json' },
        },
      );

    if (url.endsWith('/client-config')) {
      return new Response(
        JSON.stringify({ maxFileBytes: options.maxFileBytes ?? 50 * 1024 * 1024 }),
        {
          status: 200,
        },
      );
    }
    if (method === 'POST' && url.endsWith('/uploads')) {
      totalSize = Number.parseInt(headers['Upload-Length'] ?? '0', 10);
      serverOffset = 0;
      const meta = decodeMeta(headers['Upload-Metadata']);
      storedName = options.kept ?? meta.filename ?? 'notes.txt';
      return new Response(null, {
        status: 201,
        headers: {
          Location: `${url}/up1`,
          'Fvoci-Upload-Id': 'up1',
          'Tus-Resumable': TUS_RESUMABLE,
          'Upload-Offset': '0',
        },
      });
    }
    if (method === 'HEAD' && url.endsWith('/uploads/up1')) {
      headAttempts += 1;
      const headErr = options.failHead?.(headAttempts);
      if (headErr === 0) throw new TypeError('head dropped');
      if (headErr) return problem(headErr, 'internal', 'head failed');
      const headHeaders: Record<string, string> = {
        'Tus-Resumable': TUS_RESUMABLE,
        'Upload-Offset': String(serverOffset),
        'Upload-Length': String(totalSize),
      };
      if (serverOffset >= totalSize && totalSize > 0) {
        headHeaders['Fvoci-File-Id'] = 'f1.txt';
        headHeaders['Fvoci-File-Name-Base64'] = encodeB64(storedName);
      }
      return new Response(null, { status: 200, headers: headHeaders });
    }
    if (method === 'PATCH' && url.endsWith('/uploads/up1')) {
      const offset = Number.parseInt(headers['Upload-Offset'] ?? '0', 10);
      const attempt = (attempts.get(offset) ?? 0) + 1;
      attempts.set(offset, attempt);
      const size = init.body instanceof Blob ? init.body.size : 0;
      if (options.commitBeforeDropAt === offset && attempt === 1) {
        serverOffset = offset + size;
        throw new TypeError('connection dropped after commit');
      }
      const status = options.failPatch?.(offset, attempt);
      if (status === 0) throw new TypeError('no answer');
      if (status === 503) return problem(503, 'database-busy', 'busy', 'database_busy');
      if (status) return problem(status, 'internal', 'x');
      if (offset !== serverOffset) return problem(409, 'conflict', 'offset mismatch');
      serverOffset += size;
      const respHeaders: Record<string, string> = {
        'Tus-Resumable': TUS_RESUMABLE,
        'Upload-Offset': String(serverOffset),
      };
      if (serverOffset >= totalSize) {
        respHeaders['Fvoci-File-Id'] = 'f1.txt';
        respHeaders['Fvoci-File-Name-Base64'] = encodeB64(storedName);
      }
      return new Response(null, { status: 204, headers: respHeaders });
    }
    if (method === 'DELETE' && url.endsWith('/uploads/up1')) {
      return new Response(null, { status: 204, headers: { 'Tus-Resumable': TUS_RESUMABLE } });
    }
    return problem(404, 'not-found', url);
  });
  return calls;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('uploading a file to the server via TUS v1.0.0', () => {
  it('opens a TUS session, sends checksummed PATCH slices, reports progress, and completes', async () => {
    const calls = tusServer();
    const file = new File(['0123456789'], 'notes.txt', { type: 'text/plain' });
    const progress: number[] = [];
    const uploaded = await uploadInParts(
      new Http('/base'),
      { workspaceId: 'w1', containerId: 'b1' },
      file,
      { chunkBytes: 4, onProgress: ({ sentBytes }) => progress.push(sentBytes) },
    );
    expect(calls.map((call) => `${call.method} ${call.url}`)).toEqual([
      'POST /base/api/v1/w/w1/uploads',
      'PATCH /base/api/v1/w/w1/uploads/up1',
      'PATCH /base/api/v1/w/w1/uploads/up1',
      'PATCH /base/api/v1/w/w1/uploads/up1',
    ]);
    expect(calls[0]?.headers['Tus-Resumable']).toBe('1.0.0');
    expect(calls[0]?.headers['Upload-Length']).toBe('10');
    expect(decodeMeta(calls[0]?.headers['Upload-Metadata'])).toEqual({
      purpose: 'file',
      containerId: 'b1',
      filename: 'notes.txt',
      contentType: 'text/plain',
    });
    expect(calls.slice(1).map((c) => c.size)).toEqual([4, 4, 2]);
    expect(calls[1]?.headers['Content-Type']).toBe('application/offset+octet-stream');
    expect(calls[1]?.headers['Upload-Offset']).toBe('0');
    expect(calls[1]?.headers['Upload-Checksum']).toBe(await tusChecksum(new Blob(['0123'])));
    expect(progress).toEqual([4, 8, 10]);
    expect(uploaded).toEqual({
      fileId: 'f1.txt',
      name: 'notes.txt',
      size: 10,
      contentType: 'text/plain',
    });
  });

  it('computes TUS sha256 checksum header format', async () => {
    expect(await tusChecksum(new Blob(['abc']))).toBe(
      'sha256 ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=',
    );
  });

  it('resumes via HEAD Upload-Offset when a PATCH landed before the connection dropped', async () => {
    const calls = tusServer({ commitBeforeDropAt: 4 });
    const file = new File(['0123456789'], 'resume.txt');
    const uploaded = await uploadInParts(
      new Http(''),
      { workspaceId: 'w1', containerId: 'b1' },
      file,
      { chunkBytes: 4 },
    );
    expect(uploaded.fileId).toBe('f1.txt');
    expect(calls.some((c) => c.method === 'HEAD' && c.url.endsWith('/uploads/up1'))).toBe(true);
    // Offset 4 was NOT re-sent after HEAD reported offset 8.
    expect(
      calls.filter((c) => c.method === 'PATCH').map((c) => c.headers['Upload-Offset']),
    ).toEqual(['0', '4', '8']);
  });

  it('retries transient PATCH failures up to three times and terminates on exhaustion', async () => {
    const calls = tusServer({
      failPatch: (offset, attempt) =>
        offset === 4 && attempt === 1 ? 0 : offset === 4 && attempt === 2 ? 500 : undefined,
    });
    await uploadInParts(
      new Http('/api/v1'),
      { workspaceId: 'w1', containerId: 'b1' },
      new File(['0123456789'], 'a.txt'),
      { chunkBytes: 4 },
    );
    expect(
      calls.filter((c) => c.method === 'PATCH' && c.headers['Upload-Offset'] === '4'),
    ).toHaveLength(3);

    const failing = tusServer({ failPatch: () => 500 });
    const error = await uploadInParts(
      new Http(''),
      { workspaceId: 'w1', containerId: 'b1' },
      new File(['0123456789'], 'a.txt'),
      { chunkBytes: 4 },
    ).catch((caught: unknown) => caught);
    expect(isBackendError(error) && error.status).toBe(500);
    expect(failing.at(-1)).toMatchObject({ method: 'DELETE', url: '/api/v1/w/w1/uploads/up1' });
  });

  it('terminates with DELETE when aborted mid-upload', async () => {
    const calls = tusServer();
    const controller = new AbortController();
    const uploading = uploadInParts(
      new Http(''),
      { workspaceId: 'w1', containerId: 'b1' },
      new File(['0123456789'], 'a.txt'),
      {
        chunkBytes: 4,
        signal: controller.signal,
        onProgress: () => {
          controller.abort();
        },
      },
    );
    await expect(uploading).rejects.toThrow();
    expect(calls.at(-1)).toMatchObject({ method: 'DELETE', url: '/api/v1/w/w1/uploads/up1' });
  });

  it('refuses a file over maxFileBytes before opening a TUS session', async () => {
    const calls = tusServer({ maxFileBytes: 5 });
    const error = await serverBackend('')
      .upload('b1', new File(['0123456789'], 'big.bin'))
      .catch((caught: unknown) => caught);
    expect(isBackendError(error) && [error.status, error.limit, error.reason]).toEqual([
      413,
      5,
      'file_too_large',
    ]);
    expect(calls.map((c) => c.method)).toEqual(['GET']);
  });

  it('normalizes macOS NFD Korean filenames to NFC on TUS metadata and response', async () => {
    const calls = tusServer();
    const nfdName = '\u1112\u116C\u110B\u1174\u1105\u1169\u11A8.hwp';
    const nfcName = '회의록.hwp';
    const uploaded = await serverBackend('/base').upload(
      'b1',
      new File(['hello'], nfdName, { type: 'application/octet-stream' }),
    );
    expect(decodeMeta(calls[1]?.headers['Upload-Metadata']).filename).toBe(nfcName);
    expect(uploaded.name).toBe(nfcName);
    expect(/[\u1100-\u11FF]/.test(uploaded.name)).toBe(false);
  });

  it('completes an empty 0-byte file via a single 0-byte PATCH', async () => {
    const calls = tusServer();
    const uploaded = await serverBackend('').upload('b1', new File([], 'empty.txt'));
    expect(calls.map((c) => c.method)).toEqual(['GET', 'POST', 'PATCH']);
    expect(uploaded.fileId).toBe('f1.txt');
  });

  it('retries 409 lease-busy responses with HEAD recovery before succeeding', async () => {
    const calls = tusServer({
      failPatch: (offset, attempt) => (offset === 4 && attempt === 1 ? 409 : undefined),
    });
    const uploaded = await uploadInParts(
      new Http(''),
      { workspaceId: 'w1', containerId: 'b1' },
      new File(['0123456789'], 'busy.txt'),
      { chunkBytes: 4 },
    );
    expect(uploaded.fileId).toBe('f1.txt');
    expect(calls.some((c) => c.method === 'HEAD')).toBe(true);
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false);
  });

  it('recovers Fvoci-File-Id via HEAD when the final PATCH response is lost after commit', async () => {
    const calls = tusServer({ commitBeforeDropAt: 8 });
    const uploaded = await uploadInParts(
      new Http(''),
      { workspaceId: 'w1', containerId: 'b1' },
      new File(['0123456789'], 'final-drop.txt'),
      { chunkBytes: 4 },
    );
    expect(uploaded).toEqual({
      fileId: 'f1.txt',
      name: 'final-drop.txt',
      size: 10,
      contentType: 'application/octet-stream',
    });
    expect(calls.filter((c) => c.method === 'HEAD')).toHaveLength(1);
    expect(calls.some((c) => c.method === 'DELETE')).toBe(false);
  });

  it('retries transient HEAD failures before deciding whether to resend PATCH', async () => {
    const calls = tusServer({
      commitBeforeDropAt: 4,
      failHead: (attempt) => (attempt === 1 ? 0 : undefined),
    });
    const uploaded = await uploadInParts(
      new Http(''),
      { workspaceId: 'w1', containerId: 'b1' },
      new File(['0123456789'], 'head-retry.txt'),
      { chunkBytes: 4 },
    );
    expect(uploaded.fileId).toBe('f1.txt');
    expect(calls.filter((c) => c.method === 'HEAD')).toHaveLength(2);
    // Offset 4 was NOT resent with a stale offset while HEAD was recovering.
    expect(
      calls.filter((c) => c.method === 'PATCH').map((c) => c.headers['Upload-Offset']),
    ).toEqual(['0', '4', '8']);
  });
});
