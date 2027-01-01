/**
 * The steps of the router that have the server give the page: `restart`
 * (signing out, another account), and any step to another address under a
 * build newer than the tab's (`updated.current`), once for that version: that
 * one is written as any other, then the page is loaded anew on the entry the
 * history is on, with its history state. What is open goes with the page: the
 * address takes the place of its entries.
 */
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { registerActiveBodySettler, staleBuild } from '$lib/chunk-reload.svelte.ts';

import { Router } from '../../../src/app/router.svelte.ts';
import { resetStaleBuild } from '../../support/stale-build.ts';
import { overlay, type Overlay } from '../layout/overlay-host.svelte.ts';

const BOARD = { kind: 'board', workspaceId: 't', boardId: 'b' } as const;
const NEXT = { kind: 'board', workspaceId: 't', boardId: 'b2' } as const;
const OWN = '0123456789abcdef';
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
  const real = window.location;
  vi.stubGlobal('location', {
    origin: real.origin,
    get pathname() {
      return real.pathname;
    },
    get search() {
      return real.search;
    },
    get hash() {
      return real.hash;
    },
    assign: (to: string) => asked.push(`assign ${to}`),
    replace: (to: string) => asked.push(`replace ${to}`),
    reload: () => asked.push(`reload ${real.pathname}${real.search}`),
  });
}

/** The page runs build `OWN`, and the server reports `version`, or gives no answer. */
function serverHas(version: string | undefined): void {
  vi.stubGlobal('fetch', () =>
    version === undefined
      ? Promise.reject(new TypeError('Failed to fetch'))
      : Promise.resolve(Response.json({ version })),
  );
}

function newerBuild(version = NEWER): void {
  serverHas(version);
  staleBuild.live = version;
  staleBuild.detected = true;
}

beforeEach(() => {
  history.replaceState(null, '', '/w/t/boards/b');
  const script = document.createElement('script');
  script.type = 'module';
  script.setAttribute('src', `/static/index-${OWN}.js`);
  document.head.append(script);
  asked = [];
  made = [];
});

afterEach(async () => {
  vi.unstubAllGlobals();
  resetStaleBuild();
  document.head.replaceChildren();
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
  it('is written as any other: the card opened from a filtered board closes onto it', async () => {
    const board = { workspaceId: 't', boardId: 'b', viewId: 'v' };
    history.replaceState(null, '', new Router('').href(board));
    const router = new Router('');
    router.setActiveUser('u');
    router.setBoardSearch('design');
    watchLocation();
    newerBuild();
    router.openCard('c');
    const onCard = router.href({ ...board, cardId: 'c' });
    await vi.waitFor(() => {
      expect(asked).toEqual([`reload ${onCard}`]);
    });

    // The page loaded anew reads the entry it comes back on.
    const again = new Router('');
    again.setActiveUser('u');
    const stop = again.listen();
    expect(again.route).toMatchObject({ boardId: 'b', viewId: 'v', cardId: 'c' });
    const stepped = vi.spyOn(history, 'back');
    again.closeCard();
    await vi.waitFor(() => {
      expect(location.pathname).toBe(router.href(board));
    });
    // Back onto the board's own entry, filter and all: no second entry of it.
    expect(stepped).toHaveBeenCalledTimes(1);
    expect(again.boardSearch).toBe('design');
    stop();
  });

  it('keeps the path the app is served under, and what the address carries after it', async () => {
    history.replaceState(null, '', '/app/w/t/boards/b');
    const router = new Router('app');
    watchLocation();
    newerBuild();
    const reader = { kind: 'reader', workspaceId: 't', readerItemId: 'i 1' } as const;
    router.go(reader);
    await vi.waitFor(() => {
      expect(asked).toEqual([`reload ${router.href(reader)}`]);
    });
    expect(asked[0]).toMatch(/^reload \/app\/w\/t\/.*\?item=i/);
  });

  it('from inside what is open takes the place of its entry', async () => {
    const router = new Router('');
    open();
    const length = history.length;
    watchLocation();
    newerBuild();
    router.go(NEXT);
    await vi.waitFor(() => {
      expect(asked).toEqual(['reload /w/t/boards/b2']);
    });
    expect(history.length).toBe(length);
  });

  it('is loaded anew where a later step lands, Back included, and once', async () => {
    const router = new Router('');
    const stop = router.listen();
    watchLocation();
    newerBuild();
    const settling: (() => void)[] = [];
    const unregister = registerActiveBodySettler(
      () =>
        new Promise((resolve) => {
          settling.push(() => {
            resolve(true);
          });
        }),
      () => false,
    );
    router.go(NEXT);
    await vi.waitFor(() => {
      expect(settling).toHaveLength(1);
    });
    router.go({ kind: 'board', workspaceId: 't', boardId: 'b3' });
    router.go({ kind: 'board', workspaceId: 't', boardId: 'b4' });
    history.back();
    await vi.waitFor(() => {
      expect(router.route).toMatchObject({ boardId: 'b3' });
    });
    for (const done of settling) done();
    await vi.waitFor(() => {
      expect(asked).toEqual(['reload /w/t/boards/b3']);
    });
    unregister();
    stop();
  });

  it('stays in the page when what it leaves holds writing the server has not taken; the next step goes', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    // The card the step leaves: its room is asked as the step is taken, and closes with it.
    const unregister = registerActiveBodySettler(
      () => Promise.resolve(false),
      () => true,
    );
    router.go(NEXT);
    unregister();
    expect(router.route).toEqual(NEXT);
    await settle();
    expect(asked).toEqual([]);

    router.go({ kind: 'board', workspaceId: 't', boardId: 'b3' });
    await vi.waitFor(() => {
      expect(asked).toEqual(['reload /w/t/boards/b3']);
    });
  });

  it('stays in the page when the server does not answer', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    serverHas(undefined);
    router.go(NEXT);
    expect(router.route).toEqual(NEXT);
    await settle();
    expect(location.pathname).toBe('/w/t/boards/b2');
    expect(asked).toEqual([]);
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

  it('goes again for a build newer still', async () => {
    const router = new Router('');
    watchLocation();
    newerBuild();
    router.go(NEXT);
    await vi.waitFor(() => {
      expect(asked).toEqual(['reload /w/t/boards/b2']);
    });
    newerBuild('00000000000000aa');
    router.go({ kind: 'board', workspaceId: 't', boardId: 'b3' });
    await vi.waitFor(() => {
      expect(asked).toEqual(['reload /w/t/boards/b2', 'reload /w/t/boards/b3']);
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
