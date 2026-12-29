/**
 * The members of an organization, a page at a time: searches and pages that
 * answer out of order, the depth loaded kept across changes and reloads. The
 * rest of the administration is in `organizations.test.ts`.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';

import { held } from '../support/held.ts';
import { watched } from './watched.svelte.ts';
import {
  ADA,
  answerOf,
  BEA,
  organizations,
  rosterPage,
  serve,
  serveRoster,
} from './organizations.support.ts';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the organization screen', () => {
  it('pages members with cursor and drops stale out-of-order search responses', async () => {
    const [slowAnswer, fastAnswer] = [held<Response>(), held<Response>()];
    serveRoster(({ searchParams }) => {
      if (searchParams.get('q') === 'slow') return slowAnswer.promise;
      if (searchParams.get('q') === 'fast') return fastAnswer.promise;
      return searchParams.get('cursor') === 'c1' ? rosterPage([BEA]) : rosterPage([ADA], 'c1');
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
    fastAnswer.answer(rosterPage([BEA]));
    await fast;
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);

    slowAnswer.answer(rosterPage([ADA], 'c-stale'));
    await slow;
    expect(admin.members.map((m) => m.userId)).toEqual(['u2']);
    expect(admin.membersNextCursor).toBeNull();
  });

  it('prevents cursor mixing after a failed search and retries append vs replace correctly', async () => {
    const bob = (id: string, username: string) => ({ ...BEA, userId: id, username });
    let failBobOnce = true;
    let failAppendOnce = true;
    const { asked: urls } = serveRoster(({ searchParams }) => {
      if (searchParams.get('cursor') === 'c-bob') {
        if (!failAppendOnce) return rosterPage([bob('u3', 'bob2')]);
        failAppendOnce = false;
        return answerOf({ status: 500, detail: 'append boom' }, 500);
      }
      if (searchParams.get('q') === 'bob' && !searchParams.has('cursor')) {
        if (!failBobOnce) return rosterPage([bob('u2', 'bob1')], 'c-bob');
        failBobOnce = false;
        return answerOf({ status: 500, detail: 'boom' }, 500);
      }
      return rosterPage([ADA], 'c-unfiltered');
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
    const roster = [ADA, BEA, { ...BEA, userId: 'u3', username: 'cara', displayName: 'Cara' }];
    const memberUrls: string[] = [];
    const { asked } = serveRoster((url) => {
      memberUrls.push(url.href);
      // Bea's role is the new one from the change on.
      const made = asked.some((one) => one.endsWith('/members/u2/role'));
      const now = roster.map((one) => (made && one === BEA ? { ...one, role: 'admin' } : one));
      const perPage = Number(url.searchParams.get('perPage') ?? '1');
      const cursor = url.searchParams.get('cursor');
      const start = cursor ? now.findIndex((m) => m.userId === cursor) + 1 : 0;
      const slice = now.slice(start, start + perPage);
      return rosterPage(slice, start + perPage < now.length ? slice.at(-1)?.userId : null);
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
    const { asked } = serveRoster(({ searchParams }) =>
      searchParams.get('cursor') === 'c1' ? rosterPage([BEA]) : rosterPage([ADA], 'c1'),
    );
    const orgLoads = (): number => asked.filter((url) => url.endsWith('/org/o')).length;

    const admin = new OrgAdmin(organizations(), 'o');
    const stop = watched(() => {
      void admin.load();
    });
    try {
      await vi.waitFor(() => {
        expect(admin.status).toBe('ready');
      });
      expect(orgLoads()).toBe(1);

      await admin.loadMoreMembers();
      flushSync();
      expect(admin.members.map((m) => m.userId)).toEqual(['u1', 'u2']);

      // Trailing whitespace keeps trimmed query equal to loadedQuery; must not re-fire $effect.
      await admin.searchMembers('   ');
      flushSync();
      await new Promise((resolve) => setTimeout(resolve, 20));
      flushSync();
      expect(orgLoads()).toBe(1);

      await admin.searchMembers('ada');
      await admin.loadMoreMembers();
      await admin.searchMembers('ada  ');
      flushSync();
      await new Promise((resolve) => setTimeout(resolve, 20));
      flushSync();
      expect(orgLoads()).toBe(1);
    } finally {
      stop();
    }
  });

  it('bumps usageRevision immediately on removeMember even when a search supersedes full reload', async () => {
    const reloaded = held<Response>();
    let memberCalls = 0;
    serveRoster(({ searchParams }) => {
      memberCalls += 1;
      if (memberCalls === 1) return rosterPage([ADA, BEA]);
      return searchParams.get('q') === 'ada' ? rosterPage([ADA]) : reloaded.promise;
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
    reloaded.answer(rosterPage([]));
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
    const secondPage = held<Response>();
    let [holdSecondPage, secondPageAsked] = [false, false];
    serveRoster((url) => {
      memberRequests.push(url);
      if (url.searchParams.get('q') === 'cancel') return rosterPage([allMembers[0]]);
      const perPage = Number(url.searchParams.get('perPage') ?? '600');
      expect(perPage).toBeLessThanOrEqual(1000);
      const cursor = url.searchParams.get('cursor');
      const start = cursor ? Number(cursor.slice(1)) + 1 : 0;
      const slice = allMembers.slice(start, start + perPage);
      if (holdSecondPage && cursor !== null) {
        secondPageAsked = true;
        return secondPage.promise;
      }
      return rosterPage(
        slice,
        start + perPage < total ? `c${String(start + slice.length - 1)}` : null,
      );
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
      expect(secondPageAsked).toBe(true);
    });
    await admin.searchMembers('cancel');
    secondPage.answer(rosterPage(allMembers.slice(1000, 1200), 'c1199'));
    await reloading;
    expect(admin.members.map((m) => m.userId)).toEqual(['u0']);
    expect(admin.membersLoadedQuery).toBe('cancel');
  });
});
