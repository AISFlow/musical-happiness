/**
 * An import the server had no room for (429 `server_imports_busy`) is sent again
 * after the wait the server asks for, twice as long each time, while the request is
 * still under way for its screen; only after three minutes of waiting is the refusal
 * the request's. Any other refusal is the request's at once.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';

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
