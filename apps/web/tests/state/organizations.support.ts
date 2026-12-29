/** An organization's administration against a stand-in for `fetch`. */
import { vi } from 'vitest';

import { Http } from '$lib/api/http.ts';
import { ServerOrganizations } from '$lib/api/organizations.ts';

export interface Sent {
  url: string;
  method: string;
  body: unknown;
}

/** What the server answers with: JSON, a problem where it refuses, nothing with 204. */
export const answerOf = (body: unknown, status = 200): Response =>
  new Response(status === 204 ? null : JSON.stringify(body), {
    status,
    headers: { 'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json' },
  });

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
    return Promise.resolve(answerOf(answer.body ?? {}, answer.status));
  });
  return sent;
}

export const organizations = (): ServerOrganizations => new ServerOrganizations(new Http(''));

export const ADA = { userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' };
export const BEA = { userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' };

/** A page of the roster, and the cursor of the next. */
export const rosterPage = (members: unknown[], nextCursor: string | null = null): Response =>
  answerOf({ members, nextCursor });

/**
 * The organization `o`, whose roster answers as `members` says, by the address asked for; a
 * change is taken, and every other list is empty. `asked` has each address, in order.
 */
export function serveRoster(members: (url: URL) => Response | Promise<Response>): {
  asked: string[];
} {
  const asked: string[] = [];
  vi.stubGlobal('fetch', (address: string, init?: RequestInit) => {
    asked.push(address);
    const url = new URL(address, 'http://localhost');
    if ((init?.method ?? 'GET') !== 'GET') return Promise.resolve(answerOf(null, 204));
    if (url.pathname.endsWith('/org/o/members')) return Promise.resolve(members(url));
    const own = url.pathname.endsWith('/org/o');
    return Promise.resolve(answerOf(own ? { id: 'o', name: 'Acme', publicLinks: true } : []));
  });
  return { asked };
}
