/**
 * Public intake form client (`ServerPublicForms`): verifies `/api/v1/client-config`
 * receives a bounded timeout `AbortSignal` combined with any caller `signal`, and falls
 * back to the default badge URL on abort/failure so form loading never stalls.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { ServerPublicForms } from '$lib/api/public-forms.ts';

afterEach(() => {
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
  it('passes a bounded AbortSignal combined with caller signal and falls back on abort', async () => {
    let configSignal: AbortSignal | undefined;
    const caller = new AbortController();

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
        configSignal = init?.signal ?? undefined;
        return new Promise<Response>((_resolve, reject) => {
          configSignal?.addEventListener('abort', () => {
            reject(new DOMException('Aborted', 'AbortError'));
          });
          caller.abort();
        });
      }
      return Promise.resolve(new Response('{}', { status: 404 }));
    });

    const forms = new ServerPublicForms(new Http(''));
    const loaded = await forms.read('tok-1', caller.signal);
    expect(configSignal).toBeInstanceOf(AbortSignal);
    expect(configSignal?.aborted).toBe(true);
    expect(loaded.badgeUrl).toBe('https://fvoci.com');
  });

  it('passes a timeout AbortSignal even when caller omits signal', async () => {
    let configSignal: AbortSignal | undefined;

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
    const loaded = await forms.read('tok-2');
    expect(configSignal).toBeInstanceOf(AbortSignal);
    expect(loaded.badgeUrl).toBe('https://fvoci.dev/');
  });
});
