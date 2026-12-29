/**
 * The members of an organization, a page at a time: searches and pages that
 * answer out of order, the depth loaded kept across changes and reloads. The
 * rest of the administration is in `organizations.test.ts`.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';

import { watched } from './watched.svelte.ts';
import { serve, organizations } from './organizations.support.ts';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the organization screen', () => {
  it('pages members with cursor and drops stale out-of-order search responses', async () => {
    let resolveSlowSearch!: (value: Response) => void;
    let resolveFastSearch!: (value: Response) => void;
    const jsonResp = (body: unknown) =>
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    vi.stubGlobal('fetch', (url: string) => {
      if (url.endsWith('/org/o')) {
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        if (url.includes('q=slow')) {
          return new Promise<Response>((resolve) => {
            resolveSlowSearch = resolve;
          });
        }
        if (url.includes('q=fast')) {
          return new Promise<Response>((resolve) => {
            resolveFastSearch = resolve;
          });
        }
        if (url.includes('cursor=c1')) {
          return Promise.resolve(
            jsonResp({
              members: [{ userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' }],
              nextCursor: null,
            }),
          );
        }
        return Promise.resolve(
          jsonResp({
            members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
            nextCursor: 'c1',
          }),
        );
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1']);
    expect(admin.membersNextCursor).toBe('c1');

    await admin.loadMoreMembers();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);
    expect(admin.membersNextCursor).toBeNull();

    const slow = admin.searchMembers('slow');
    const fast = admin.searchMembers('fast');
    resolveFastSearch(
      jsonResp({
        members: [{ userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' }],
        nextCursor: null,
      }),
    );
    await fast;
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);

    resolveSlowSearch(
      jsonResp({
        members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
        nextCursor: 'c-stale',
      }),
    );
    await slow;
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);
    expect(admin.membersNextCursor).toBeNull();
  });

  it('prevents cursor mixing after a failed search and retries append vs replace correctly', async () => {
    const urls: string[] = [];
    let failBobOnce = true;
    let failAppendOnce = true;
    const jsonResp = (body: unknown, status = 200) =>
      new Response(JSON.stringify(body), {
        status,
        headers: {
          'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
        },
      });
    vi.stubGlobal('fetch', (url: string) => {
      urls.push(url);
      if (url.endsWith('/org/o')) {
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        if (url.includes('q=bob') && !url.includes('cursor=')) {
          if (failBobOnce) {
            failBobOnce = false;
            return Promise.resolve(jsonResp({ status: 500, detail: 'boom' }, 500));
          }
          return Promise.resolve(
            jsonResp({
              members: [{ userId: 'u2', username: 'bob1', displayName: 'Bob 1', role: 'member' }],
              nextCursor: 'c-bob',
            }),
          );
        }
        if (url.includes('cursor=c-bob')) {
          if (failAppendOnce) {
            failAppendOnce = false;
            return Promise.resolve(jsonResp({ status: 500, detail: 'append boom' }, 500));
          }
          return Promise.resolve(
            jsonResp({
              members: [{ userId: 'u3', username: 'bob2', displayName: 'Bob 2', role: 'member' }],
              nextCursor: null,
            }),
          );
        }
        return Promise.resolve(
          jsonResp({
            members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
            nextCursor: 'c-unfiltered',
          }),
        );
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.membersNextCursor).toBe('c-unfiltered');

    // Search for "bob" fails on page 1: old cursor is cleared and loadMoreMembers is a no-op.
    await admin.searchMembers('bob');
    expect(admin.membersError).toBe(true);
    expect(admin.membersErrorKind).toBe('replace');
    expect(admin.membersNextCursor).toBeNull();
    const beforeLoadMore = urls.length;
    await admin.loadMoreMembers();
    expect(urls.length).toBe(beforeLoadMore);

    // Retry re-runs page 1 for "bob" (no cursor), never mixing c-unfiltered with q=bob.
    await admin.retryMembers();
    expect(admin.membersError).toBe(false);
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);
    expect(admin.membersNextCursor).toBe('c-bob');
    expect(urls.some((u) => u.includes('cursor=c-unfiltered') && u.includes('q=bob'))).toBe(false);

    // Append fails -> retryMembers retries the append with cursor=c-bob and appends u3.
    await admin.loadMoreMembers();
    expect(admin.membersError).toBe(true);
    expect(admin.membersErrorKind).toBe('append');
    expect(admin.membersNextCursor).toBe('c-bob');
    await admin.retryMembers();
    expect(admin.membersError).toBe(false);
    expect(admin.members.map((m) => m.userId)).toEqual(['u2', 'u3']);
    expect(admin.membersNextCursor).toBeNull();
  });

  it('preserves loaded depth on role change/removal after load-more and clears membersLoading on failed load', async () => {
    const roster = [
      { userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' },
      { userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' },
      { userId: 'u3', username: 'cara', displayName: 'Cara', role: 'member' },
    ];
    const memberUrls: string[] = [];
    const jsonResp = (body: unknown, status = 200) =>
      new Response(JSON.stringify(body), {
        status,
        headers: {
          'Content-Type': status >= 400 ? 'application/problem+json' : 'application/json',
        },
      });
    vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET';
      if (method === 'PUT' && url.endsWith('/members/u2/role')) {
        const target = roster.find((m) => m.userId === 'u2');
        if (target) target.role = 'admin';
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (url.endsWith('/org/o')) {
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        memberUrls.push(url);
        const parsed = new URL(url, 'http://localhost');
        const perPage = Number(parsed.searchParams.get('perPage') ?? '1');
        const cursor = parsed.searchParams.get('cursor');
        const start = cursor ? roster.findIndex((m) => m.userId === cursor) + 1 : 0;
        const slice = roster.slice(start, start + perPage);
        const nextCursor = start + perPage < roster.length ? (slice.at(-1)?.userId ?? null) : null;
        return Promise.resolve(jsonResp({ members: slice, nextCursor }));
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1']);
    await admin.loadMoreMembers();
    expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);

    // Mutating a role reloads with perPage=2, keeping both loaded rows intact.
    expect(await admin.setRole('u2', 'admin')).toBe(true);
    expect(memberUrls.at(-1)).toContain('perPage=2');
    expect(admin.members.map((m) => [m.userId, m.role])).toEqual([
      ['u1', 'admin'],
      ['u2', 'admin'],
    ]);

    // A failed full load must clear membersLoading (never stay stuck at true).
    serve({ 'GET /api/v1/org/o': { status: 500, body: { status: 500 } } });
    const failing = new OrgAdmin(organizations(), 'o');
    await failing.load();
    expect(failing.status).toBe('failed');
    expect(failing.membersLoading).toBe(false);
    expect(failing.membersSearching).toBe(false);
  });

  it('does not loop when OrgAdmin.load() runs inside $effect after loadMore and trailing whitespace search', async () => {
    let orgLoads = 0;
    const jsonResp = (body: unknown) =>
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    vi.stubGlobal('fetch', (url: string) => {
      if (url.endsWith('/org/o')) {
        orgLoads += 1;
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        if (url.includes('cursor=c1')) {
          return Promise.resolve(
            jsonResp({
              members: [{ userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' }],
              nextCursor: null,
            }),
          );
        }
        return Promise.resolve(
          jsonResp({
            members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
            nextCursor: 'c1',
          }),
        );
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    const stop = watched(() => {
      void admin.load();
    });
    try {
      await vi.waitFor(() => {
        expect(admin.status).toBe('ready');
      });
      expect(orgLoads).toBe(1);

      await admin.loadMoreMembers();
      flushSync();
      expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);

      // Trailing whitespace keeps trimmed query equal to loadedQuery; must not re-fire $effect.
      await admin.searchMembers('   ');
      flushSync();
      await new Promise((resolve) => setTimeout(resolve, 20));
      flushSync();
      expect(orgLoads).toBe(1);

      await admin.searchMembers('ada');
      await admin.loadMoreMembers();
      await admin.searchMembers('ada  ');
      flushSync();
      await new Promise((resolve) => setTimeout(resolve, 20));
      flushSync();
      expect(orgLoads).toBe(1);
    } finally {
      stop();
    }
  });

  it('bumps usageRevision immediately on removeMember even when a search supersedes full reload', async () => {
    let resolveReloadMembers!: (value: Response) => void;
    let memberCalls = 0;
    const jsonResp = (body: unknown) =>
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET';
      if (method === 'DELETE' && url.endsWith('/members/u2')) {
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      if (url.endsWith('/org/o')) {
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        memberCalls += 1;
        if (memberCalls === 1) {
          return Promise.resolve(
            jsonResp({
              members: [
                { userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' },
                { userId: 'u2', username: 'bea', displayName: 'Bea', role: 'member' },
              ],
              nextCursor: null,
            }),
          );
        }
        if (url.includes('q=ada')) {
          return Promise.resolve(
            jsonResp({
              members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
              nextCursor: null,
            }),
          );
        }
        return new Promise<Response>((resolve) => {
          resolveReloadMembers = resolve;
        });
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load();
    const beforeRemove = admin.usageRevision;

    const removing = admin.removeMember('u2');
    await vi.waitFor(() => {
      expect(admin.usageRevision).toBe(beforeRemove + 1);
    });
    // Concurrent search supersedes the full-reload roster fetch sequence.
    await admin.searchMembers('ada');
    resolveReloadMembers(jsonResp({ members: [], nextCursor: null }));
    expect(await removing).toBe(true);
    expect(admin.usageRevision).toBe(beforeRemove + 1);
    expect(admin.members.map((m) => m.userId)).toEqual(['u1']);
  });

  it('preserves > 1,000 loaded member depth across full reload with perPage <= 1000 and cancellation', async () => {
    const total = 1250;
    const allMembers = Array.from({ length: total }, (_, index) => ({
      userId: `u${String(index)}`,
      username: `user${String(index)}`,
      displayName: `User ${String(index)}`,
      role: index === 0 ? 'admin' : 'member',
    }));
    const memberRequests: URL[] = [];
    let holdSecondPage = false;
    let resolveSecondPage!: (value: Response) => void;
    const jsonResp = (body: unknown) =>
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    vi.stubGlobal('fetch', (url: string) => {
      if (url.endsWith('/org/o')) {
        return Promise.resolve(jsonResp({ id: 'o', name: 'Acme', publicLinks: true }));
      }
      if (url.includes('/org/o/members')) {
        const parsed = new URL(url, 'http://localhost');
        memberRequests.push(parsed);
        const q = parsed.searchParams.get('q');
        if (q === 'cancel') {
          return Promise.resolve(jsonResp({ members: [allMembers[0]], nextCursor: null }));
        }
        const perPage = Number(parsed.searchParams.get('perPage') ?? '600');
        expect(perPage).toBeLessThanOrEqual(1000);
        const cursor = parsed.searchParams.get('cursor');
        const start = cursor ? Number(cursor.slice(1)) + 1 : 0;
        const slice = allMembers.slice(start, start + perPage);
        const nextCursor = start + perPage < total ? `c${String(start + slice.length - 1)}` : null;
        if (holdSecondPage && cursor !== null) {
          return new Promise<Response>((resolve) => {
            resolveSecondPage = resolve;
          });
        }
        return Promise.resolve(jsonResp({ members: slice, nextCursor }));
      }
      return Promise.resolve(jsonResp([]));
    });

    const admin = new OrgAdmin(organizations(), 'o');
    await admin.load(); // 600
    await admin.loadMoreMembers(); // 1200
    expect(admin.members).toHaveLength(1200);
    expect(admin.membersNextCursor).toBe('c1199');

    memberRequests.length = 0;
    await admin.load();
    expect(admin.members).toHaveLength(1200);
    expect(admin.membersNextCursor).toBe('c1199');
    expect(
      memberRequests.map((u) => [u.searchParams.get('cursor'), u.searchParams.get('perPage')]),
    ).toEqual([
      [null, '1000'],
      ['c999', '200'],
    ]);

    // Cancelling mid-pagination via a search prevents stale follow-up pages from overwriting.
    holdSecondPage = true;
    const reloading = admin.load();
    await vi.waitFor(() => {
      expect(typeof resolveSecondPage).toBe('function');
    });
    await admin.searchMembers('cancel');
    resolveSecondPage(jsonResp({ members: allMembers.slice(1000, 1200), nextCursor: 'c1199' }));
    await reloading;
    expect(admin.members.map((m) => m.userId)).toEqual(['u0']);
    expect(admin.membersLoadedQuery).toBe('cancel');
  });
});
