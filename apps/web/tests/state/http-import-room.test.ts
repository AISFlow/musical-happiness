/**
 * An import the server had no room for (429 `server_imports_busy`) is sent again
 * after the wait the server asks for (in the body, or else its `Retry-After`), twice as
 * long each time and never shorter than asked, while the request is still under way
 * for its screen; three minutes after the first refusal, by a clock the device's sleep
 * does not stop, the refusal is the request's. One that carries a file's bytes, and
 * any other refusal, is the request's at once.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { fileForm } from '$lib/api/upload-name.ts';

const IMPORT = '/api/v1/w/{workspaceId}/archive/import';
const PARAMS = { workspaceId: 'w1' };
const BODY = { uploadId: 'u1' };

/** A refusal as the server sends it. */
function refusal(status: number, reason: string, retryAfter?: number): Response {
  return new Response(
    JSON.stringify({
      type: `/problems/${reason}`,
      title: reason,
      status,
      detail: reason,
      reason,
      retryAfter,
    }),
    { status, headers: { 'Content-Type': 'application/problem+json' } },
  );
}

/** A refusal for want of room that names its wait only in the `Retry-After` header. */
function headerOnly(retryAfter: string): () => Response {
  return () =>
    new Response(
      JSON.stringify({
        type: '/problems/server_imports_busy',
        title: 'server_imports_busy',
        status: 429,
        detail: 'server_imports_busy',
        reason: 'server_imports_busy',
      }),
      {
        status: 429,
        headers: { 'Content-Type': 'application/problem+json', 'Retry-After': retryAfter },
      },
    );
}

/** Answers the requests with `answers` in turn (the last for every one after), and counts them. */
function answering(...answers: (() => Response)[]): { sent: () => number } {
  let sent = 0;
  vi.stubGlobal('fetch', () => {
    const answer = answers[Math.min(sent, answers.length - 1)];
    sent += 1;
    return Promise.resolve(answer?.() ?? new Response(null, { status: 204 }));
  });
  return { sent: () => sent };
}

const full = (retryAfter?: number) => () => refusal(429, 'server_imports_busy', retryAfter);
const imported = () => new Response(JSON.stringify({ containers: [] }), { status: 200 });

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('an import the server had no room for', () => {
  it('is sent again after the wait the server asks for, and its answer is the request’s', async () => {
    const server = answering(full(10), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await vi.advanceTimersByTimeAsync(9_999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ containers: [] });
    expect(server.sent()).toBe(2);
  });

  it('waits twice as long each time it is refused again, a minute at most', async () => {
    const server = answering(full(10), full(10), full(10), full(10), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    const sentAt = async (milliseconds: number, count: number) => {
      await vi.advanceTimersByTimeAsync(milliseconds - 1);
      expect(server.sent()).toBe(count - 1);
      await vi.advanceTimersByTimeAsync(1);
      expect(server.sent()).toBe(count);
    };
    await sentAt(10_000, 2);
    await sentAt(20_000, 3);
    await sentAt(40_000, 4);
    await sentAt(60_000, 5);
    await expect(answer).resolves.toEqual({ containers: [] });
  });

  it('waits ten seconds first when the server names no wait', async () => {
    const server = answering(full(), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await vi.advanceTimersByTimeAsync(9_999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ containers: [] });
  });

  it('waits as long as the Retry-After header asks when the body names no wait', async () => {
    const server = answering(headerOnly('30'), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await vi.advanceTimersByTimeAsync(29_999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ containers: [] });
    expect(server.sent()).toBe(2);
  });

  it('waits until the date a Retry-After header names', async () => {
    const at = new Date(Date.now() + 45_000).toUTCString();
    const server = answering(headerOnly(at), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await vi.advanceTimersByTimeAsync(44_999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ containers: [] });
  });

  it('never waits less than the server asks, even past a minute', async () => {
    const server = answering(full(90), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await vi.advanceTimersByTimeAsync(89_999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ containers: [] });
  });

  it('is refused at once when the server asks for a wait longer than the time left', async () => {
    const server = answering(full(200), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    const refused = expect(answer).rejects.toMatchObject({
      status: 429,
      reason: 'server_imports_busy',
    });
    await vi.advanceTimersByTimeAsync(300_000);
    await refused;
    expect(server.sent()).toBe(1);
  });

  it('is not sent again when the device slept past three minutes during a wait', async () => {
    const server = answering(full(10), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    const refused = expect(answer).rejects.toMatchObject({
      status: 429,
      reason: 'server_imports_busy',
    });
    await vi.advanceTimersByTimeAsync(1_000);
    // Asleep: the clock goes on, and the wait's timer fires only on waking.
    vi.setSystemTime(Date.now() + 200_000);
    await vi.advanceTimersByTimeAsync(9_000);
    await refused;
    expect(server.sent()).toBe(1);
  });

  it('is not sent again when it carries a file, so its bytes go up once', async () => {
    const server = answering(full(10), imported);
    const answer = new Http('').request(IMPORT, PARAMS, {
      method: 'POST',
      form: fileForm(new File(['<opml/>'], 'feeds.opml')),
    });
    const refused = expect(answer).rejects.toMatchObject({
      status: 429,
      reason: 'server_imports_busy',
    });
    await vi.advanceTimersByTimeAsync(60_000);
    await refused;
    expect(server.sent()).toBe(1);
  });

  it('is refused for good once the waits would pass three minutes', async () => {
    const server = answering(full(10));
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    let settled = false;
    const refused = expect(
      answer.finally(() => {
        settled = true;
      }),
    ).rejects.toMatchObject({ status: 429, reason: 'server_imports_busy' });
    // 10 + 20 + 40 + 60 seconds; one more minute would make 190 seconds.
    await vi.advanceTimersByTimeAsync(129_999);
    expect(settled).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    await refused;
    expect(server.sent()).toBe(5);
  });

  it('is given up while it waits, and sent no more', async () => {
    const server = answering(full(10), imported);
    const stop = new AbortController();
    const answer = new Http('').request(IMPORT, PARAMS, {
      method: 'POST',
      json: BODY,
      signal: stop.signal,
    });
    const given = expect(answer).rejects.toBe('closed');
    await vi.advanceTimersByTimeAsync(5_000);
    stop.abort('closed');
    await given;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(server.sent()).toBe(1);
  });

  it('is sent again under the new session cookie when one came while a send was out, after waits', async () => {
    // Two waits for room, then its third send is answered 401 under the cookie a
    // password change replaced meanwhile: the waits do not use up the resends that a
    // rotation of the cookie is owed.
    let cookie = 'old';
    let answerThird = (): void => undefined;
    const third = new Promise<void>((resolve) => {
      answerThird = resolve;
    });
    let imports = 0;
    vi.stubGlobal('fetch', async (url: string) => {
      if (url.endsWith('/users/me/password')) {
        cookie = 'new';
        return new Response(null, { status: 204 });
      }
      imports += 1;
      const sentUnder = cookie;
      if (imports <= 2) return full(10)();
      if (imports === 3) await third;
      return sentUnder === 'new' ? imported() : refusal(401, 'unauthorized');
    });
    const http = new Http('');
    const answer = http.request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await vi.advanceTimersByTimeAsync(30_000);
    expect(imports).toBe(3);
    await http.request(
      '/api/v1/users/me/password',
      {},
      { method: 'PUT', json: { password: 'a long password' }, rotates: true },
    );
    answerThird();
    await expect(answer).resolves.toEqual({ containers: [] });
    expect(imports).toBe(4);
  });
});

describe('a refusal that is not the server’s lack of room', () => {
  it('is the request’s at once: an import of the reader’s own is running', async () => {
    const server = answering(() => refusal(429, 'import_running'), imported);
    const answer = new Http('').request(IMPORT, PARAMS, { method: 'POST', json: BODY });
    await expect(answer).rejects.toMatchObject({ status: 429, reason: 'import_running' });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(server.sent()).toBe(1);
  });
});

describe('what an import tells of being out', () => {
  it('is out as it is sent, and let go before each wait for room', async () => {
    answering(full(10), imported);
    const told: boolean[] = [];
    const answer = new Http('').request(IMPORT, PARAMS, {
      method: 'POST',
      json: BODY,
      onOut: (out) => told.push(out),
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(told).toEqual([true, false]);
    await vi.advanceTimersByTimeAsync(10_000);
    await answer;
    expect(told).toEqual([true, false, true]);
  });

  it('is let go before it waits on a cookie rotation after a 401, and may be given up then', async () => {
    let rotated = (): void => undefined;
    const rotation = new Promise<void>((resolve) => {
      rotated = resolve;
    });
    let imports = 0;
    vi.stubGlobal('fetch', async (url: string, init: RequestInit = {}) => {
      if (init.method === 'PUT') {
        await rotation;
        return new Response(null, { status: 204 });
      }
      imports += 1;
      return refusal(401, 'unauthorized');
    });
    const http = new Http('');
    const setting = http.request(
      '/api/v1/users/me/password',
      {},
      { method: 'PUT', json: { password: 'a long password' }, rotates: true },
    );
    const told: boolean[] = [];
    const stop = new AbortController();
    const answer = http
      .request(IMPORT, PARAMS, {
        method: 'POST',
        json: BODY,
        signal: stop.signal,
        onOut: (out) => told.push(out),
      })
      .catch((error: unknown) => error);
    await vi.advanceTimersByTimeAsync(0);
    expect(told).toEqual([true, false]);
    stop.abort();
    expect(await answer).toMatchObject({ name: 'AbortError' });
    rotated();
    await setting;
    expect(imports).toBe(1);
  });
});
