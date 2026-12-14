/**
 * Archives on the server, against a stand-in for `fetch`: an export read
 * with its progress and saved under the server's name, a refusal read as
 * every other one, and an import sent in parts and ended by `importArchive`.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { serverBackend } from './support.ts';
import { dispositionName } from '$lib/api/download.ts';
import { isBackendError } from '$lib/state/backend.ts';

afterEach(() => {
  vi.unstubAllGlobals();
});

/** A body that arrives in the given pieces. */
function streamOf(pieces: string[]): ReadableStream<Uint8Array> {
  const encoder = new TextEncoder();
  return new ReadableStream({
    start(controller) {
      for (const piece of pieces) controller.enqueue(encoder.encode(piece));
      controller.close();
    },
  });
}

describe('an export', () => {
  it('is read with its progress, under the name the server gives', async () => {
    const urls: string[] = [];
    vi.stubGlobal('fetch', (url: string) => {
      urls.push(url);
      return Promise.resolve(
        new Response(streamOf(['PK', '1234', 'ab']), {
          status: 200,
          headers: {
            'Content-Length': '8',
            'Content-Disposition': 'attachment; filename=archive-2026-11-11.fvoci',
          },
        }),
      );
    });
    const seen: [number, number][] = [];
    const archive = await serverBackend('/base').exportContainer('b1', {
      onProgress: (progress) => seen.push([progress.sentBytes, progress.totalBytes]),
    });
    expect(urls).toEqual(['/base/api/v1/w/w1/containers/b1/archive/export']);
    expect(archive.name).toBe('archive-2026-11-11.fvoci');
    expect(await archive.bytes.text()).toBe('PK1234ab');
    expect(seen).toEqual([
      [0, 8],
      [2, 8],
      [6, 8],
      [8, 8],
    ]);
  });

  it('lets a refusal through as every request does, asking for it once', async () => {
    const urls: string[] = [];
    vi.stubGlobal('fetch', (url: string) => {
      urls.push(url);
      return Promise.resolve(
        new Response(
          JSON.stringify({
            type: '/problems/sharing-disabled',
            title: 'Sharing disabled',
            status: 403,
            detail: 'no',
            reason: 'sharing_disabled',
          }),
          { status: 403, headers: { 'Content-Type': 'application/problem+json' } },
        ),
      );
    });
    const refused = await serverBackend('')
      .exportWorkspace('t1')
      .catch((error: unknown) => error);
    expect(isBackendError(refused) && [refused.status, refused.reason]).toEqual([
      403,
      'sharing_disabled',
    ]);
    expect(urls).toEqual(['/api/v1/w/t1/archive/export']);
  });

  it('reads the name of a Content-Disposition, plain, quoted or encoded', () => {
    expect(dispositionName('attachment; filename=a.fvoci')).toBe('a.fvoci');
    expect(dispositionName('attachment; filename="a b.zip"')).toBe('a b.zip');
    expect(dispositionName("attachment; filename*=UTF-8''%EB%B3%B4%EB%93%9C.zip")).toBe('보드.zip');
    // Legacy macOS NFD percent-encoded and plain headers normalize to NFC.
    const nfdEncoded = encodeURIComponent('\u1112\u116C\u110B\u1174\u1105\u1169\u11A8.hwp');
    expect(dispositionName(`attachment; filename*=UTF-8''${nfdEncoded}`)).toBe('회의록.hwp');
    expect(
      dispositionName('attachment; filename="\u1112\u116C\u110B\u1174\u1105\u1169\u11A8.hwp"'),
    ).toBe('회의록.hwp');
    expect(dispositionName(null)).toBeUndefined();
  });
});

function decodeTusMetadata(raw: string | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  if (!raw) return out;
  for (const pair of raw.split(',').map((s) => s.trim())) {
    const [key, b64] = pair.split(' ');
    if (key && b64) out[key] = Buffer.from(b64, 'base64').toString('utf8');
  }
  return out;
}

describe('an import', () => {
  function importServer(maxImportBytes: number) {
    const calls: {
      method: string;
      url: string;
      headers: Record<string, string>;
      json: unknown;
    }[] = [];
    vi.stubGlobal('fetch', async (url: string, init: RequestInit = {}) => {
      const method = init.method ?? 'GET';
      const headers = Object.fromEntries(new Headers(init.headers).entries()) as Record<
        string,
        string
      >;
      calls.push({
        method,
        url,
        headers,
        json: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
      });
      const answer = (status: number, body?: unknown, extra: Record<string, string> = {}) =>
        new Response(body === undefined ? null : JSON.stringify(body), {
          status,
          headers: {
            'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
            ...extra,
          },
        });
      if (url.endsWith('/client-config')) return answer(200, { maxFileBytes: 10, maxImportBytes });
      if (method === 'POST' && url.endsWith('/uploads')) {
        return new Response(null, {
          status: 201,
          headers: {
            'Tus-Resumable': '1.0.0',
            Location: `${url}/up9`,
            'Fvoci-Upload-Id': 'up9',
            'Upload-Offset': '0',
          },
        });
      }
      if (method === 'PATCH' && url.endsWith('/uploads/up9')) {
        const start = Number.parseInt(headers['upload-offset'] ?? '0', 10);
        const len = init.body instanceof Blob ? init.body.size : 0;
        return new Response(null, {
          status: 204,
          headers: {
            'Tus-Resumable': '1.0.0',
            'Upload-Offset': String(start + len),
          },
        });
      }
      if (url.endsWith('/archive/import')) {
        const body = (typeof init.body === 'string' ? JSON.parse(init.body) : {}) as {
          format?: 'fvoci' | 'trello' | 'notion';
        };
        return answer(200, {
          format: body.format ?? 'fvoci',
          imported: { boards: 1, wikis: 0, cards: 2, pages: 0, comments: 0, files: 0 },
          membersLeftOut: 2,
          containerIds: ['c1'],
          skipped: [],
          warnings: [],
        });
      }
      return answer(404, { type: '/problems/not-found', status: 404, detail: 'no' });
    });
    return calls;
  }

  it('opens a TUS import upload, sends the bytes and names the upload to import', async () => {
    const calls = importServer(100);
    const seen: number[] = [];
    const imported = await serverBackend('').importArchive(
      't1',
      new File(['12345678'], 'boards.fvoci', { type: 'application/zip' }),
      { onProgress: (progress) => seen.push(progress.sentBytes) },
    );
    expect(imported).toEqual({
      format: 'fvoci',
      imported: { boards: 1, wikis: 0, cards: 2, pages: 0, comments: 0, files: 0 },
      membersLeftOut: 2,
      containerIds: ['c1'],
      skipped: [],
      warnings: [],
    });
    expect(calls.map((call) => `${call.method} ${call.url}`)).toEqual([
      'GET /api/v1/client-config',
      'POST /api/v1/w/t1/uploads',
      'PATCH /api/v1/w/t1/uploads/up9',
      'POST /api/v1/w/t1/archive/import',
    ]);
    expect(calls[1]?.headers['upload-length']).toBe('8');
    expect(decodeTusMetadata(calls[1]?.headers['upload-metadata'])).toEqual({
      purpose: 'import',
      filename: 'boards.fvoci',
      contentType: 'application/zip',
    });
    expect(calls[3]?.json).toEqual({ uploadId: 'up9' });
    expect(seen).toEqual([8]);
  });

  it('forwards explicit format (`trello` / `notion`) on the import request body', async () => {
    const calls = importServer(100);
    const trello = await serverBackend('').importArchive(
      't1',
      new File(['{"lists":[]}'], 'trello.json', { type: 'application/json' }),
      { format: 'trello' },
    );
    expect(trello.format).toBe('trello');
    expect(calls.at(-1)?.json).toEqual({ uploadId: 'up9', format: 'trello' });

    const notion = await serverBackend('').importArchive(
      't1',
      new File(['PK123456'], 'notion.zip', { type: 'application/zip' }),
      { format: 'notion' },
    );
    expect(notion.format).toBe('notion');
    expect(calls.at(-1)?.json).toEqual({ uploadId: 'up9', format: 'notion' });
  });

  it('forwards the grouping of notes with their format', async () => {
    const calls = importServer(100);
    await serverBackend('').importArchive(
      't1',
      new File(['PK123456'], 'takeout.zip', { type: 'application/zip' }),
      { format: 'keep', grouping: 'month' },
    );
    expect(calls.at(-1)?.json).toEqual({ uploadId: 'up9', format: 'keep', grouping: 'month' });

    await serverBackend('').importArchive(
      't1',
      new File(['<en-export/>'], 'Recipes.enex', { type: 'application/xml' }),
      { format: 'evernote' },
    );
    expect(calls.at(-1)?.json).toEqual({ uploadId: 'up9', format: 'evernote' });
  });

  it('refuses an archive over the server’s limit before sending anything', async () => {
    const calls = importServer(5);
    const refused = await serverBackend('')
      .importArchive('t1', new File(['12345678'], 'big.fvoci'))
      .catch((error: unknown) => error);
    expect(isBackendError(refused) && [refused.status, refused.limit, refused.reason]).toEqual([
      413,
      5,
      'archive_too_large',
    ]);
    expect(calls.map((call) => call.url)).toEqual(['/api/v1/client-config']);
  });
});

describe('an import handed to the server', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  /**
   * A server that takes the bytes and answers each request that asks for the import
   * with the next of `answers`; what was asked, and when the import was held, in turn.
   * A part waits for `sent` before it is answered.
   */
  function handingServer(
    answers: (() => Response)[],
    sent: (signal: AbortSignal | null | undefined) => Promise<void> = () => Promise.resolve(),
  ) {
    const events: string[] = [];
    vi.stubGlobal('fetch', async (url: string, init: RequestInit = {}) => {
      const method = init.method ?? 'GET';
      const path = url.replace(/^\/api\/v1(\/w\/t1)?/, '');
      events.push(`${method} ${path}`);
      const answer = (status: number, body: unknown) =>
        new Response(JSON.stringify(body), {
          status,
          headers: {
            'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
          },
        });
      if (path === '/client-config') return answer(200, { maxFileBytes: 10, maxImportBytes: 100 });
      if (method === 'POST' && path === '/uploads') {
        return new Response(null, {
          status: 201,
          headers: { 'Tus-Resumable': '1.0.0', 'Fvoci-Upload-Id': 'up9', 'Upload-Offset': '0' },
        });
      }
      if (method === 'PATCH') {
        await sent(init.signal);
        return new Response(null, {
          status: 204,
          headers: { 'Tus-Resumable': '1.0.0', 'Upload-Offset': '8' },
        });
      }
      if (method === 'DELETE') return new Response(null, { status: 204 });
      return (answers.shift() ?? (() => answer(500, { status: 500, detail: 'unexpected' })))();
    });
    const onHeld = (held: boolean): void => {
      events.push(held ? 'held' : 'let go');
    };
    return { events, onHeld };
  }

  const summary = () =>
    new Response(
      JSON.stringify({
        format: 'fvoci',
        imported: { boards: 1, wikis: 0, cards: 0, pages: 0, comments: 0, files: 0 },
        membersLeftOut: 0,
        containerIds: ['c1'],
        skipped: [],
        warnings: [],
      }),
      { status: 200, headers: { 'Content-Type': 'application/json' } },
    );
  const archive = () => new File(['12345678'], 'boards.fvoci');

  it('is held from the moment its import is asked for, after the last of its bytes', async () => {
    const { events, onHeld } = handingServer([summary]);
    await serverBackend('').importArchive('t1', archive(), { onHeld });
    expect(events).toEqual([
      'GET /client-config',
      'POST /uploads',
      'PATCH /uploads/up9',
      'held',
      'POST /archive/import',
    ]);
  });

  it('is let go while the server has no room for it, and held again as it is asked again', async () => {
    vi.useFakeTimers();
    const busy = () =>
      new Response(JSON.stringify({ status: 429, reason: 'server_imports_busy' }), {
        status: 429,
        headers: { 'Content-Type': 'application/problem+json', 'Retry-After': '1' },
      });
    const { events, onHeld } = handingServer([busy, summary]);
    const importing = serverBackend('').importArchive('t1', archive(), { onHeld });
    await vi.waitFor(() => {
      expect(events.at(-1)).toBe('let go');
    });
    await vi.advanceTimersByTimeAsync(1000);
    await importing;
    expect(events.slice(3)).toEqual([
      'held',
      'POST /archive/import',
      'let go',
      'held',
      'POST /archive/import',
    ]);
  });

  it('is never held when it is given up before its bytes are all sent: the upload is ended', async () => {
    const unanswered = (signal: AbortSignal | null | undefined) =>
      new Promise<void>((_resolve, reject) => {
        signal?.addEventListener('abort', () => {
          reject(signal.reason as Error);
        });
      });
    const { events, onHeld } = handingServer([summary], unanswered);
    const stop = new AbortController();
    const importing = serverBackend('')
      .importArchive('t1', archive(), { onHeld, signal: stop.signal })
      .catch((error: unknown) => error);
    await vi.waitFor(() => {
      expect(events).toContain('PATCH /uploads/up9');
    });
    stop.abort();
    expect(await importing).toMatchObject({ name: 'AbortError' });
    await vi.waitFor(() => {
      expect(events.at(-1)).toBe('DELETE /uploads/up9');
    });
    expect(events).not.toContain('held');
    expect(events).not.toContain('POST /archive/import');
  });

  it('leaves the upload to the server when the answer of a held import is lost', async () => {
    const { events, onHeld } = handingServer([
      () => {
        throw new TypeError('connection reset');
      },
    ]);
    const lost = await serverBackend('')
      .importArchive('t1', archive(), { onHeld })
      .catch((error: unknown) => error);
    expect(isBackendError(lost) && lost.status).toBe(0);
    expect(events.slice(3)).toEqual(['held', 'POST /archive/import']);
  });

  it('is held as a Day One import is asked for, too', async () => {
    const { events, onHeld } = handingServer([summary]);
    await serverBackend('').importDiaryDayOne('t1', 'd1', new File(['12345678'], 'Export.zip'), {
      onHeld,
    });
    expect(events.slice(2)).toEqual(['PATCH /uploads/up9', 'held', 'POST /diaries/import']);
  });
});

describe('an export that does not arrive whole', () => {
  it('is no archive when the body ends before its length', async () => {
    vi.stubGlobal('fetch', () =>
      Promise.resolve(
        new Response(streamOf(['PK12']), { status: 200, headers: { 'Content-Length': '10' } }),
      ),
    );
    const refused = await serverBackend('')
      .exportContainer('b1')
      .catch((error: unknown) => error);
    expect(isBackendError(refused) && refused.status).toBe(0);
  });

  it('reads runtime maxImportBytes from client-config', async () => {
    vi.stubGlobal('fetch', (url: string) =>
      Promise.resolve(
        new Response(
          JSON.stringify(
            url.endsWith('/client-config') ? { maxFileBytes: 10, maxImportBytes: 42_000 } : {},
          ),
          { status: 200, headers: { 'Content-Type': 'application/json' } },
        ),
      ),
    );
    expect(await serverBackend('').maxImportBytes()).toBe(42_000);
  });
});
