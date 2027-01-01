/**
 * Where the reader was going when a sign-in through a provider took them
 * away (`return-to.ts`), and which of their organizations the settings offer
 * to connect (`sign-in-organizations.ts`).
 */
import { render } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Account } from '$lib/state/backend.ts';

import App from '../../../src/app/App.svelte';
import * as backends from '../../../src/app/backend.ts';
import {
  keepReturn,
  keepSiteReturn,
  resume,
  returnToSite,
  takeReturn,
} from '../../../src/app/return-to.ts';
import { Router } from '../../../src/app/router.svelte.ts';
import { signInChoices, signInOrganizations } from '../../../src/app/sign-in-organizations.ts';

import { setup } from '../../state/support.ts';

/** What the app gives its shell, which is not drawn here. */
let shell: { onProvider: (orgId: string) => Promise<void> } | undefined;
vi.mock('../../../src/app/WorkspaceShellHost.svelte', () => ({
  default: (_anchor: unknown, props: NonNullable<typeof shell>) => {
    shell = props;
  },
}));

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

describe('the way back from a provider', () => {
  it('leads to the hub of today in the workspace its address named, and keeps no more of it', async () => {
    history.replaceState(null, '', '/today?ws=w-2&token=secret#part');
    const { backend } = setup();
    const startOidc = vi.fn(() => Promise.resolve('https://idp.example/authorize'));
    const started = { backend, account: { startOidc } as unknown as Account };
    vi.spyOn(backends, 'startBackend').mockResolvedValue({
      ...started,
      hangul: () => Promise.resolve(true),
    });
    const { unmount } = render(App, { router: new Router('') });
    await vi.waitFor(() => {
      expect(shell).toBeDefined();
    });
    const assign = vi.fn();
    vi.stubGlobal('location', { pathname: location.pathname, search: location.search, assign });
    await shell?.onProvider('org');
    vi.unstubAllGlobals();
    expect(assign).toHaveBeenCalledExactlyOnceWith('https://idp.example/authorize');
    expect(sessionStorage.getItem('fvoci:return-to')).toContain('"/today?ws=w-2"');
    unmount();

    history.replaceState(null, '', '/');
    const router = new Router('');
    resume(router, new URLSearchParams());
    expect(router.route).toEqual({ kind: 'todayHub', workspaceId: 'w-2' });
    expect(`${location.pathname}${location.search}`).toBe('/today?ws=w-2');
  });

  it.each([
    ['/w/t/boards/b/v/c', '/w/t/boards/b/v/c'],
    ['/w/t/reader?item=a%26b', '/w/t/reader?item=a%26b'],
    ['/w/t/diaries/d/03-01?year=2024', '/w/t/diaries/d/03-01?year=2024'],
    // Of a query, what the app reads, where it can be what it says.
    ['/today?ws=//evil.example', '/today'],
    ['/w/t?next=https://evil.example', '/w/t'],
    ['//evil.example/today?ws=w-2', '/'],
    ['/nowhere?ws=w-2', '/'],
    ['/base/today?ws=w-2', '/base/today?ws=w-2', 'base'],
    ['/today?ws=w-2', '/base', 'base'],
  ])('leads from %s to %s', (path, there, base = '') => {
    history.replaceState(null, '', `/${base}`);
    sessionStorage.setItem('fvoci:return-to', JSON.stringify({ path, at: Date.now() }));
    resume(new Router(base), new URLSearchParams());
    expect(`${location.pathname}${location.search}`).toBe(there);
  });

  it('leads to no public link, which is no page of the app', () => {
    history.replaceState(null, '', '/');
    keepReturn('/shared/b/v?r=token');
    const router = new Router('');
    const go = vi.spyOn(router, 'go').mockReturnValue();
    resume(router, new URLSearchParams());
    expect(go).not.toHaveBeenCalled();
  });
});

describe('the published site to come back to', () => {
  const SITE_KEY = 'fvoci:return-to-site';

  /** The addresses the browser is sent to, in place of the going (jsdom has none). */
  function sentTo(): string[] {
    const sent: string[] = [];
    vi.stubGlobal('location', {
      ...{ pathname: '/', search: '', hash: '', origin: 'https://fvoci.example' },
      assign: (address: string) => sent.push(address),
      replace: (address: string) => sent.push(address),
    });
    return sent;
  }

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('is loaded anew, once, at the address of its route', () => {
    const sent = sentTo();
    keepSiteReturn('/s/team-handbook', 1_000);
    returnToSite(new Router(''), 2_000);
    returnToSite(new Router(''), 2_000);
    keepSiteReturn('/base/s/team-handbook/page-1', 1_000);
    returnToSite(new Router('base'), 2_000);
    expect(sent).toEqual(['/s/team-handbook', '/base/s/team-handbook/page-1']);
  });

  it('is written from what was read of the kept path, not as the path was kept', () => {
    const sent = sentTo();
    keepSiteReturn('/s//team%20book/"><img src=x>', 1_000);
    returnToSite(new Router(''), 2_000);
    expect(sent).toEqual(['/s/team%20book/%22%3E%3Cimg%20src%3Dx%3E']);
  });

  it('is no other address, however it came to be kept', () => {
    const sent = sentTo();
    for (const path of [
      'javascript:alert(1)//s/x',
      'https://elsewhere.example/s/x',
      '//elsewhere.example/s/x',
      '/\\elsewhere.example/s/x',
      '/s',
      '/s/one/two/three',
      '/w/one/boards/b',
      '/other/s/x',
      7,
      null,
    ]) {
      sessionStorage.setItem(SITE_KEY, JSON.stringify({ path, at: 1_000 }));
      returnToSite(new Router(path === '/other/s/x' ? 'base' : ''), 1_001);
    }
    for (const stored of ['no json', '"/s/x"', '{"path":"/s/x"}', '{"path":"/s/x","at":2000}']) {
      sessionStorage.setItem(SITE_KEY, stored);
      returnToSite(new Router(''), 1_001);
    }
    keepSiteReturn('/s/x', 1_000);
    returnToSite(new Router(''), 1_000 + 15 * 60 * 1000);
    expect(sent).toEqual([]);
    expect(sessionStorage.getItem(SITE_KEY)).toBeNull();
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
