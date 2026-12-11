/**
 * A JSON body over 64 KiB the server did not read, for room (429
 * `large_bodies_busy`) or pace (408 `request_too_slow`), is sent again by
 * itself after the wait the server asks for or a wait that doubles, for up to
 * five minutes from the first refusal, the requests' own time included; only
 * then is the refusal the request's. Any other refusal is the request's at
 * once, and so is this one for a request whose writer sends it again itself
 * (`resends: false`). Sent again, it says the account it was refused under.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { BackendError } from '$lib/state/backend.ts';

const CARD = '/api/v1/w/{workspaceId}/cards/{cardId}';
const PARAMS = { workspaceId: 'w1', cardId: 'c1' };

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

/** Answers the requests with `answers` in turn, and counts them. */
function answering(...answers: (() => Response)[]): { sent: () => number } {
  let sent = 0;
  vi.stubGlobal('fetch', () => {
    const answer = answers[Math.min(sent, answers.length - 1)];
    sent += 1;
    return Promise.resolve(answer?.() ?? new Response(null, { status: 204 }));
  });
  return { sent: () => sent };
}

const busy = (retryAfter?: number) => () => refusal(429, 'large_bodies_busy', retryAfter);
const saved = () => new Response(JSON.stringify({ id: 'c1' }), { status: 200 });

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('a large body the server had no room for', () => {
  it('is sent once more after the wait the server asks for', async () => {
    const server = answering(busy(2), saved);
    const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: { pad: 'x' } });
    await vi.advanceTimersByTimeAsync(1999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ id: 'c1' });
    expect(server.sent()).toBe(2);
  });

  it('is sent again until there is room, each wait doubled where the server asks for less', async () => {
    const server = answering(busy(1), busy(1), busy(1), saved);
    const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: {} });
    await vi.advanceTimersByTimeAsync(13_999);
    expect(server.sent()).toBe(3);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ id: 'c1' });
    expect(server.sent()).toBe(4);
  });

  it('is refused only once it has been sent again for five minutes', async () => {
    const server = answering(busy(1));
    const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: {} });
    const refused = expect(answer).rejects.toMatchObject({
      status: 429,
      reason: 'large_bodies_busy',
    });
    // Waits of 2, 4, 8, 16, 32 and then 60 seconds: the next would pass five minutes.
    await vi.advanceTimersByTimeAsync(241_999);
    expect(server.sent()).toBe(8);
    await vi.advanceTimersByTimeAsync(1);
    await refused;
    expect(server.sent()).toBe(9);
    await vi.advanceTimersByTimeAsync(600_000);
    expect(server.sent()).toBe(9);
  });

  it('is sent again after a body that came too slowly, as one without room is', async () => {
    const server = answering(() => refusal(408, 'request_too_slow'), saved);
    const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: {} });
    await vi.advanceTimersByTimeAsync(1999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ id: 'c1' });
    expect(server.sent()).toBe(2);
  });

  it('waits as long as a minute when the server asks, and no longer', async () => {
    const server = answering(busy(3600), saved);
    const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: {} });
    await vi.advanceTimersByTimeAsync(59_999);
    expect(server.sent()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    await expect(answer).resolves.toEqual({ id: 'c1' });
    expect(server.sent()).toBe(2);
  });

  it('is not sent again once the request is given up while it waits', async () => {
    const server = answering(busy(1), saved);
    const giving = new AbortController();
    const answer = new Http('').request(CARD, PARAMS, {
      method: 'PATCH',
      json: {},
      signal: giving.signal,
    });
    const given = expect(answer).rejects.toBe('gone');
    await vi.advanceTimersByTimeAsync(500);
    giving.abort('gone');
    await given;
    await vi.advanceTimersByTimeAsync(5000);
    expect(server.sent()).toBe(1);
  });
});

describe('a large body sent again', () => {
  it('is sent for five minutes from the first refusal, the requests’ own time included', async () => {
    const start = Date.now();
    const sent: number[] = [];
    // The server takes twenty seconds to refuse each.
    vi.stubGlobal('fetch', () => {
      sent.push(Date.now() - start);
      return new Promise((resolve) => {
        setTimeout(() => {
          resolve(busy(1)());
        }, 20_000);
      });
    });
    const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: {} });
    const refused = expect(answer).rejects.toMatchObject({ reason: 'large_bodies_busy' });
    await vi.advanceTimersByTimeAsync(900_000);
    await refused;
    // Refused first at 20 s; waits of 2, 4, 8, 16, 32 and 60 seconds, each after a
    // twenty-second request: the next send, at 342 s, would be past 320 s.
    expect(sent).toEqual([0, 22_000, 46_000, 74_000, 110_000, 162_000, 242_000]);
  });

  it('is not sent again here when its writer sends it again itself', async () => {
    const server = answering(busy(1), saved);
    const answer = new Http('').request(CARD, PARAMS, {
      method: 'PATCH',
      json: {},
      resends: false,
    });
    await expect(answer).rejects.toMatchObject({ status: 429, reason: 'large_bodies_busy' });
    await vi.advanceTimersByTimeAsync(600_000);
    expect(server.sent()).toBe(1);
  });

  it('says, sent again, the account it was refused under, though another signed in since', async () => {
    const accounts: (string | null)[] = [];
    const answers = [busy(2), saved];
    vi.stubGlobal('fetch', (_address: string, init: RequestInit) => {
      accounts.push(new Headers(init.headers).get('X-Fvoci-Account'));
      return Promise.resolve((answers.shift() ?? saved)());
    });
    const http = new Http('');
    let account = 'ann';
    http.account = () => account;
    const answer = http.request(CARD, PARAMS, { method: 'PATCH', json: {} });
    await vi.advanceTimersByTimeAsync(1_000);
    account = 'bob';
    await vi.advanceTimersByTimeAsync(1_000);
    await answer;
    expect(accounts).toEqual([null, 'ann']);
  });
});

it('a refusal for any other reason is not sent again', async () => {
  const server = answering(() => refusal(429, 'rate_limited', 1), saved);
  const answer = new Http('').request(CARD, PARAMS, { method: 'PATCH', json: {} });
  const refused = expect(answer).rejects.toBeInstanceOf(BackendError);
  await vi.advanceTimersByTimeAsync(5000);
  await refused;
  expect(server.sent()).toBe(1);
});
