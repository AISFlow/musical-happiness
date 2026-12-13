/**
 * Where the reader was going when a sign-in through a provider took them
 * away (`return-to.ts`), and which of their organizations the settings offer
 * to connect (`sign-in-organizations.ts`).
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { keepReturn, takeReturn } from '../../../src/app/return-to.ts';
import { signInChoices, signInOrganizations } from '../../../src/app/sign-in-organizations.ts';

beforeEach(() => {
  sessionStorage.clear();
});

describe('the address to come back to', () => {
  it('is taken once, for a while', () => {
    keepReturn('/w/one/boards/b', 1_000);
    expect(takeReturn(2_000)).toBe('/w/one/boards/b');
    expect(takeReturn(2_000)).toBeUndefined();

    keepReturn('/w/one', 1_000);
    expect(takeReturn(1_000 + 16 * 60 * 1000)).toBeUndefined();
    // Forgotten as it was read, also when it was too old.
    expect(takeReturn(2_000)).toBeUndefined();
  });

  it('is a path of this site only', () => {
    for (const elsewhere of [
      'https://elsewhere.example/',
      '//elsewhere.example/w/x',
      '/\\elsewhere.example/w/x',
      '\\elsewhere.example',
      'w/one',
    ]) {
      keepReturn(elsewhere, 1_000);
      expect(takeReturn(1_001)).toBeUndefined();
    }
    for (const stored of ['"/w/one"', '{"path":"//elsewhere.example","at":1000}', 'no json']) {
      sessionStorage.setItem('fvoci:return-to', stored);
      expect(takeReturn(1_001)).toBeUndefined();
    }
  });
});

describe('the organizations offered to connect', () => {
  it('are those with a provider, once each, by the workspaces the reader knows them by', async () => {
    const asked: string[] = [];
    const found = await signInOrganizations(
      [
        { id: 'a1', title: 'First of A', orgId: 'a' },
        { id: 'a2', title: 'Second of A', orgId: 'a' },
        { id: 'b1', title: '', orgId: 'b' },
        { id: 'c1', title: 'Of C', orgId: 'c' },
        { id: 'd1', title: 'Of D', orgId: 'd' },
        { id: 'm1', title: 'Of none' },
        { id: 'own', title: '', orgId: 'mine', kind: 'personal' },
      ],
      (orgId) => {
        asked.push(orgId);
        const of = (organization: { id: string; name: string; oidc: boolean }) =>
          Promise.resolve({ organization, registrationOpen: true });
        if (orgId === 'a') return of({ id: 'a', name: '', oidc: true });
        if (orgId === 'b') return of({ id: 'b', name: 'Bee', oidc: true });
        if (orgId === 'c') return of({ id: 'c', name: 'Sea', oidc: false });
        return Promise.reject(new Error('not read'));
      },
    );
    expect(asked).toEqual(['a', 'b', 'c', 'd']);
    expect(found).toEqual([
      { orgId: 'a', name: 'First of A, Second of A' },
      { orgId: 'b', name: 'Bee' },
    ]);
  });

  it('count those that could not be read apart from those without a provider', async () => {
    const workspaces = [
      { id: 'a1', title: 'Of A', orgId: 'a' },
      { id: 'b1', title: 'Of B', orgId: 'b' },
      { id: 'c1', title: 'Of C', orgId: 'c' },
    ];
    const of = (organization: { id: string; name: string; oidc: boolean }) =>
      Promise.resolve({ organization, registrationOpen: true });
    const partly = await signInChoices(workspaces, (orgId) => {
      if (orgId === 'a') return of({ id: 'a', name: '', oidc: true });
      if (orgId === 'b') return of({ id: 'b', name: '', oidc: false });
      return Promise.reject(new Error('not read'));
    });
    expect(partly).toEqual({
      organizations: [{ orgId: 'a', name: 'Of A' }],
      unread: 1,
      unreadOrgIds: ['c'],
    });

    const none = await signInChoices(workspaces, () => Promise.reject(new Error('not read')));
    expect(none).toEqual({ organizations: [], unread: 3, unreadOrgIds: ['a', 'b', 'c'] });
    const without = await signInChoices(workspaces, (orgId) =>
      of({ id: orgId, name: '', oidc: false }),
    );
    expect(without).toEqual({ organizations: [], unread: 0, unreadOrgIds: [] });
  });

  it('bounds a hanging lookup by deadline and aborts its per-request signal so resolved organizations are still returned', async () => {
    vi.useFakeTimers();
    try {
      let rejectLate: ((reason: Error) => void) | undefined;
      const seenSignals = new Map<string, AbortSignal | undefined>();
      const workspaces = [
        { id: 'a1', title: 'Of A', orgId: 'a' },
        { id: 'b1', title: 'Of B', orgId: 'b' },
      ];
      const pending = signInChoices(
        workspaces,
        (orgId, signal) => {
          seenSignals.set(orgId, signal);
          if (orgId === 'a') {
            return Promise.resolve({
              organization: { id: 'a', name: 'Acme', oidc: true },
              registrationOpen: true,
            });
          }
          return new Promise((_resolve, reject) => {
            rejectLate = reject;
          });
        },
        { timeoutMs: 250 },
      );

      expect(seenSignals.get('b')?.aborted).toBe(false);
      await vi.advanceTimersByTimeAsync(250);
      await expect(pending).resolves.toEqual({
        organizations: [{ orgId: 'a', name: 'Of A' }],
        unread: 1,
        unreadOrgIds: ['b'],
      });
      expect(seenSignals.get('b')?.aborted).toBe(true);
      // A late rejection after the deadline must not become an unhandled rejection.
      rejectLate?.(new Error('late network error'));
      await Promise.resolve();
    } finally {
      vi.useRealTimers();
    }
  });

  it('cancels pending lookups and forwards abort to their request signals when outer signal fires', async () => {
    const controller = new AbortController();
    let requestSignal: AbortSignal | undefined;
    const workspaces = [{ id: 'a1', title: 'Of A', orgId: 'a' }];
    const pending = signInChoices(
      workspaces,
      (_orgId, signal) => {
        requestSignal = signal;
        return new Promise(() => undefined);
      },
      {
        timeoutMs: 60_000,
        signal: controller.signal,
      },
    );
    expect(requestSignal?.aborted).toBe(false);
    controller.abort();
    expect(requestSignal?.aborted).toBe(true);
    await expect(pending).resolves.toEqual({
      organizations: [],
      unread: 1,
      unreadOrgIds: ['a'],
    });
  });
});
