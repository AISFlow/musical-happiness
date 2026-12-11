/**
 * The steps of the router that have the server give the page: `restart`
 * (signing out, another account), and any step to another address under a
 * build newer than the tab's (`updated.current`), once for that version. What
 * is open goes with the page: the address takes the place of its entries.
 */
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { registerActiveBodySettler, staleBuild } from '$lib/chunk-reload.svelte.ts';

import { Router } from '../../../src/app/router.svelte.ts';
import { resetStaleBuild } from '../../support/stale-build.ts';
import { overlay, type Overlay } from '../layout/overlay-host.svelte.ts';

const BOARD = { kind: 'board', workspaceId: 't', boardId: 'b' } as const;
const NEXT = { kind: 'board', workspaceId: 't', boardId: 'b2' } as const;
const NEWER = 'fedcba9876543210';

/** Lets a `history.back()` and its `popstate` happen. */
const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 20));

let asked: string[];
let made: Overlay[];

/** Something open with an entry of its own in the history. */
function open(): void {
  const one = overlay();
  made.push(one);
  one.open = true;
  flushSync();
}

/** `location`, with what asks the server for a page kept instead of done. */
function watchLocation(): void {
  const { pathname, search, hash } = window.location;
  vi.stubGlobal('location', {
    pathname,
    search,
    hash,
    assign: (to: string) => asked.push(`assign ${to}`),
    replace: (to: string) => asked.push(`replace ${to}`),
  });
}

function newerBuild(version = NEWER): void {
  staleBuild.live = version;
  staleBuild.detected = true;
}

beforeEach(() => {
  history.replaceState(null, '', '/w/t/boards/b');
  asked = [];
  made = [];
});

afterEach(async () => {
  vi.unstubAllGlobals();
  resetStaleBuild();
  for (const one of made) one.destroy();
  await settle();
});

describe('restart', () => {
  it('asks the server for the route, after the entry it is on', () => {
    watchLocation();
    new Router('app').restart({});
    new Router('app').restart({ workspaceId: 't' }, { query: 'next=1' });
    new Router('').restart({}, { replace: true });
    expect(asked).toEqual(['assign /app/', 'assign /app/w/t?next=1', 'replace /']);
  });

  it('puts the route in place of the entry of what is open', () => {
    open();
    watchLocation();
    new Router('app').restart({});
    expect(asked).toEqual(['replace /app/']);
  });

  it('steps back over all but one entry of what is open, and puts the route in place of that one', async () => {
    const before = history.length;
    open();
    open();
    expect(history.length).toBe(before + 2);
    const stepped = vi.spyOn(history, 'back');
    watchLocation();
    new Router('app').restart({});
    expect(asked).toEqual([]);
    await vi.waitFor(() => {
      expect(asked).toEqual(['replace /app/']);
    });
    expect(stepped).toHaveBeenCalledTimes(1);
  });
});

describe('a step of the router under a newer build', () => {
  it('goes through the server once, bodies settled first, and leaves the page as it is meanwhile', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    const pushed = vi.spyOn(history, 'pushState');
    const unregister = registerActiveBodySettler(() => {
      asked.push('settled');
      return Promise.resolve();
    });

    router.go(NEXT);
    await vi.waitFor(() => {
      expect(asked).toEqual(['settled', 'assign /w/t/boards/b2']);
    });
    expect(router.route).toEqual(BOARD);
    expect(pushed).not.toHaveBeenCalled();
    unregister();
  });

  it('keeps the path the app is served under, and what the address carries after it', async () => {
    history.replaceState(null, '', '/app/w/t/boards/b');
    const router = new Router('app');
    watchLocation();
    newerBuild();
    router.go({ kind: 'reader', workspaceId: 't', readerItemId: 'i 1' });
    await vi.waitFor(() => {
      expect(asked).toHaveLength(1);
    });
    expect(asked[0]).toBe(
      `assign ${router.href({ kind: 'reader', workspaceId: 't', readerItemId: 'i 1' })}`,
    );
    expect(asked[0]).toMatch(/^assign \/app\/w\/t\/.*\?item=i/);
  });

  it('from inside what is open puts the address in place of its entry', async () => {
    const router = new Router('');
    open();
    watchLocation();
    newerBuild();
    router.go(NEXT);
    await vi.waitFor(() => {
      expect(asked).toEqual(['replace /w/t/boards/b2']);
    });
  });

  it('stays in the page when the tab was already loaded anew for that version', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    router.go(NEXT);
    await vi.waitFor(() => {
      expect(asked).toHaveLength(1);
    });

    router.go({ kind: 'board', workspaceId: 't', boardId: 'b3' });
    expect(router.route).toMatchObject({ boardId: 'b3' });
    await settle();
    expect(asked).toHaveLength(1);
  });

  it('goes through the server again for a build newer still', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    router.go(NEXT);
    newerBuild('00000000000000aa');
    router.go({ kind: 'board', workspaceId: 't', boardId: 'b3' });
    await vi.waitFor(() => {
      expect(asked).toEqual(['assign /w/t/boards/b2', 'assign /w/t/boards/b3']);
    });
  });

  it('that replaces the entry, or goes nowhere, stays in the page', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    router.go(BOARD);
    router.go(NEXT, { replace: true });
    expect(router.route).toEqual(NEXT);
    await settle();
    expect(asked).toEqual([]);
  });

  it('is an ordinary one while no newer build is known', async () => {
    const router = new Router('');
    watchLocation();
    router.go(NEXT);
    expect(router.route).toEqual(NEXT);
    await settle();
    expect(asked).toEqual([]);
  });
});
