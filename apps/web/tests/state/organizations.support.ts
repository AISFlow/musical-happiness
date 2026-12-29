/** An organization's administration against a stand-in for `fetch`. */
import { vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { ServerOrganizations } from '$lib/api/organizations.ts';

export interface Sent {
  url: string;
  method: string;
  body: unknown;
}

/** Answers each request by its address, and keeps what was sent. */
export function serve(answers: Record<string, { status?: number; body?: unknown }>): Sent[] {
  const sent: Sent[] = [];
  vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
    const method = init.method ?? 'GET';
    sent.push({
      url,
      method,
      body: typeof init.body === 'string' ? JSON.parse(init.body) : undefined,
    });
    const answer = answers[`${method} ${url.split('?')[0]}`] ?? { status: 404, body: {} };
    const status = answer.status ?? 200;
    return Promise.resolve(
      new Response(status === 204 ? null : JSON.stringify(answer.body ?? {}), {
        status,
        headers: {
          'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
        },
      }),
    );
  });
  return sent;
}

export const organizations = (): ServerOrganizations => new ServerOrganizations(new Http(''));
