/**
 * A read asked for while the page is on its way to another waits until it stays
 * after all, and is never sent if it goes (`leaving.ts`): WebKit refuses it and
 * tells it as an error. A change, or one sent as the page goes, goes at once.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';

const ENTRY = '/api/v1/w/{workspaceId}/entry';
const PLACE = { workspaceId: 'w1' };

/** Answers every request `200 {}`, and keeps the method of each, as it was sent. */
function answering(): string[] {
  const sent: string[] = [];
  vi.stubGlobal('fetch', (_url: string, init: RequestInit) => {
    sent.push(init.method ?? 'GET');
    return Promise.resolve(Response.json({}));
  });
  return sent;
}

/** The page starts to leave; `holdBack`: a handler of its own asks the reader first. */
function leave(holdBack = false): void {
  if (holdBack) {
    window.addEventListener(
      'beforeunload',
      (event) => {
        event.preventDefault();
      },
      { once: true },
    );
  }
  window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
}

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(async () => {
  // Whatever a test left leaving stays from here, and a read it held goes to its
  // stub before the stub goes: sent to no server, it would reject unawaited.
  window.dispatchEvent(new Event('pageshow'));
  await vi.advanceTimersByTimeAsync(0);
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('a read while the page leaves', () => {
  it('is not sent until the page is shown again', async () => {
    const sent = answering();
    leave();
    const read = new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(sent).toEqual([]);
    window.dispatchEvent(new Event('pageshow'));
    await expect(read).resolves.toEqual({});
    expect(sent).toEqual(['GET']);
  });

  it('is sent once the reader acts on the page, or after a while', async () => {
    const sent = answering();
    leave();
    const pressed = new Http('').bytes(ENTRY, PLACE);
    window.dispatchEvent(new Event('pointerdown'));
    await pressed;
    expect(sent).toEqual(['GET']);
    leave();
    const waited = new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(1_499);
    expect(sent).toEqual(['GET']);
    await vi.advanceTimersByTimeAsync(1);
    await waited;
    expect(sent).toEqual(['GET', 'GET']);
  });

  it('waits as well when it is a POST that only asks (`reads`)', async () => {
    const sent = answering();
    leave();
    const read = new Http('').request(ENTRY, PLACE, { method: 'POST', json: ['u1'], reads: true });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(sent).toEqual([]);
    window.dispatchEvent(new Event('pageshow'));
    await read;
    expect(sent).toEqual(['POST']);
  });

  it('waits as well when a handler of the page asks the reader first: they may still go', async () => {
    const sent = answering();
    leave(true);
    void new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(1_499);
    // The page goes: the read was never sent (afterEach lets it go to the stub).
    expect(sent).toEqual([]);
  });

  it('asked about, and stayed on, sends the read once the page has the focus again', async () => {
    const sent = answering();
    leave(true);
    const read = new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(100);
    expect(sent).toEqual([]);
    window.dispatchEvent(new Event('focus'));
    await expect(read).resolves.toEqual({});
    expect(sent).toEqual(['GET']);
  });

  it('given up while it waits, rejects with the reason as it was given', async () => {
    const sent = answering();
    leave();
    for (const reason of [new Error('given up'), 'route-change', { why: 'route-change' }]) {
      const giveUp = new AbortController();
      const read = new Http('').request(ENTRY, PLACE, { signal: giveUp.signal });
      giveUp.abort(reason);
      await expect(read).rejects.toBe(reason);
    }
    const before = new Http('').request(ENTRY, PLACE, { signal: AbortSignal.abort('gone') });
    await expect(before).rejects.toBe('gone');
    expect(sent).toEqual([]);
  });

  it('let go into a failure, rejects to whoever asked, as one never held would', async () => {
    let sent = 0;
    vi.stubGlobal('fetch', () => {
      sent += 1;
      return Promise.reject(new TypeError('Failed to fetch'));
    });
    leave();
    const read = new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(sent).toBe(0);
    window.dispatchEvent(new Event('pageshow'));
    await expect(read).rejects.toMatchObject({ status: 0 });
    expect(sent).toBe(1);
  });
});

/** A click on a link to `href`, its navigation held back as a browser's own would not be. */
function clickLink(href: string): void {
  const link = document.createElement('a');
  link.href = href;
  link.textContent = 'link';
  document.body.append(link);
  document.addEventListener(
    'click',
    (event) => {
      event.preventDefault();
    },
    { once: true },
  );
  link.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  link.remove();
}

describe('a link to another program', () => {
  it('is no leaving in the task of its click, and a later one is', async () => {
    const sent = answering();
    clickLink('mailto:someone@example.com');
    leave();
    await new Http('').request(ENTRY, PLACE);
    expect(sent).toEqual(['GET']);
    // The click's task is over: a `beforeunload` now is a leaving.
    await vi.advanceTimersByTimeAsync(0);
    leave();
    const held = new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(100);
    expect(sent).toEqual(['GET']);
    window.dispatchEvent(new Event('pageshow'));
    await expect(held).resolves.toEqual({});
    expect(sent).toEqual(['GET', 'GET']);
  });

  it('is told from a link to a page, which leaves', async () => {
    const sent = answering();
    clickLink('https://example.com/next');
    leave();
    const held = new Http('').request(ENTRY, PLACE);
    await vi.advanceTimersByTimeAsync(100);
    expect(sent).toEqual([]);
    window.dispatchEvent(new Event('pageshow'));
    await expect(held).resolves.toEqual({});
    expect(sent).toEqual(['GET']);
  });
});

describe('a change while the page leaves', () => {
  it('goes at once, as does a read sent as the page goes', async () => {
    const sent = answering();
    leave();
    await new Http('').request(ENTRY, PLACE, { method: 'PATCH', json: {} });
    await new Http('').request(ENTRY, PLACE, { keepalive: true });
    expect(sent).toEqual(['PATCH', 'GET']);
  });
});
