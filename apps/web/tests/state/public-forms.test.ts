/**
 * Public intake form client (`ServerPublicForms`): verifies `/api/v1/client-config`
 * is bounded by a local `AbortController` timeout (without `AbortSignal.any` or
 * `AbortSignal.timeout`, keeping Safari 16.4–17.3 working) and falls back to the
 * default badge URL on timeout/failure so form loading never stalls.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { ServerPublicForms } from '$lib/api/public-forms.ts';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const FORM_BODY = {
  title: 'Intake',
  description: 'Send us details',
  fields: [],
  showBadge: true,
  consentRequired: false,
  consentText: '',
  consentUrl: '',
};

describe('ServerPublicForms badge config fetch', () => {
  it('aborts a stalled client-config fetch on timeout, falls back, and allows retry', async () => {
    vi.useFakeTimers();
    let configSignal: AbortSignal | undefined;
    let configAttempts = 0;

    vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
      if (url.includes('/api/v1/forms/')) {
        return Promise.resolve(
          new Response(JSON.stringify(FORM_BODY), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }),
        );
      }
      if (url.includes('/api/v1/client-config')) {
        configAttempts += 1;
        configSignal = init?.signal ?? undefined;
        if (configAttempts === 1) {
          return new Promise<Response>((_resolve, reject) => {
            configSignal?.addEventListener('abort', () => {
              reject(new DOMException('Aborted', 'AbortError'));
            });
          });
        }
        return Promise.resolve(
          new Response(JSON.stringify({ formBadgeUrl: 'https://fvoci.dev' }), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }),
        );
      }
      return Promise.resolve(new Response('{}', { status: 404 }));
    });

    const forms = new ServerPublicForms(new Http(''));
    const pending = forms.read('tok-1');
    await vi.advanceTimersByTimeAsync(3_000);
    const timedOut = await pending;
    expect(configSignal).toBeInstanceOf(AbortSignal);
    expect(configSignal?.aborted).toBe(true);
    expect(timedOut.badgeUrl).toBe('https://fvoci.com');

    // Failed cache entry was cleared, so a later read retries and resolves the configured URL.
    const retried = await forms.read('tok-1');
    expect(configAttempts).toBe(2);
    expect(retried.badgeUrl).toBe('https://fvoci.dev/');
  });

  it('succeeds with showBadge: true and caller signal when AbortSignal.any is undefined', async () => {
    let configSignal: AbortSignal | undefined;
    const caller = new AbortController();
    const origAny = Object.getOwnPropertyDescriptor(AbortSignal, 'any');
    const origTimeout = Object.getOwnPropertyDescriptor(AbortSignal, 'timeout');
    Object.defineProperty(AbortSignal, 'any', { value: undefined, configurable: true });
    Object.defineProperty(AbortSignal, 'timeout', { value: undefined, configurable: true });

    try {
      vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
        if (url.includes('/api/v1/forms/')) {
          return Promise.resolve(
            new Response(JSON.stringify(FORM_BODY), {
              status: 200,
              headers: { 'Content-Type': 'application/json' },
            }),
          );
        }
        configSignal = init?.signal ?? undefined;
        return Promise.resolve(
          new Response(JSON.stringify({ formBadgeUrl: 'https://fvoci.dev' }), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          }),
        );
      });

      const forms = new ServerPublicForms(new Http(''));
      const loaded = await forms.read('tok-2', caller.signal);
      expect(configSignal).toBeInstanceOf(AbortSignal);
      expect(configSignal?.aborted).toBe(false);
      expect(loaded.badgeUrl).toBe('https://fvoci.dev/');
    } finally {
      if (origAny) Object.defineProperty(AbortSignal, 'any', origAny);
      else Reflect.deleteProperty(AbortSignal, 'any');
      if (origTimeout) Object.defineProperty(AbortSignal, 'timeout', origTimeout);
      else Reflect.deleteProperty(AbortSignal, 'timeout');
    }
  });
});
