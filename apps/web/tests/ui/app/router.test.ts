/** Addresses: discriminated union `Route` parsing, formatting, and history navigation. */
import { beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import {
  forgetFragmentToken,
  forgetInviteToken,
  readFragmentToken,
  takeInviteToken,
} from '$lib/fragment-token.ts';
import { localeOfSetting, matchLocale } from '../../../src/app/locale.ts';
import { goToPlace, routeOfPlace } from '../../../src/app/places.ts';
import {
  cardIdOf,
  isSharedRoute,
  parseRoute,
  placeRoute,
  readBasePath,
  routePath,
  Router,
  shownContainerId,
} from '../../../src/app/router.svelte.ts';

type Route = ReturnType<typeof parseRoute>;

/** Reads an address written whole: its path, and its query where it has one. */
function read(address: string, base = ''): Route {
  const query = address.indexOf('?');
  if (query === -1) return parseRoute(address, base);
  return parseRoute(address.slice(0, query), base, address.slice(query));
}

const board = { kind: 'board', workspaceId: 't', boardId: 'b' } as const;
const trip = { kind: 'trip', workspaceId: 't', tripId: 'x' } as const;
const diary = { kind: 'diary', workspaceId: 'me', diaryId: 'd' } as const;
const course = { kind: 'course', workspaceId: 'ws', courseId: 'c1' } as const;

/** The address the page is on: its path and its query. */
const shown = (): string => `${location.pathname}${location.search}`;
/** What the page keeps with its place in the history. */
const kept = (): Record<string, unknown> => (history.state ?? {}) as Record<string, unknown>;

/** A router that follows the history until the test ends, on `address` where one is given. */
function listening(address?: string, userId?: string): Router {
  if (address !== undefined) history.replaceState(null, '', address);
  const router = new Router('');
  if (userId !== undefined) router.setActiveUser(userId);
  onTestFinished(router.listen());
  return router;
}

/** Takes a step that goes through the history, and waits until the page has arrived. */
async function popped(step: () => void): Promise<void> {
  const arrived = new Promise((resolve) => {
    window.addEventListener('popstate', resolve, { once: true });
  });
  step();
  await arrived;
}
const back = (): Promise<void> =>
  popped(() => {
    history.back();
  });
const forward = (): Promise<void> =>
  popped(() => {
    history.forward();
  });

describe('reading an address', () => {
  it.each<[string, Route, string?]>([
    ['/', { kind: 'home' }],
    ['/app', { kind: 'home' }, 'app'],
    ['/w/t', { kind: 'workspace', workspaceId: 't' }],
    ['/w/t/boards', { kind: 'workspace', workspaceId: 't' }],
    // A board, its view and its card, each optional from the right.
    ['/w/t/boards/b', board],
    ['/app/w/t/boards/b', board, 'app'],
    ['/w/t/boards/b/v', { ...board, viewId: 'v' }],
    ['/w/t/boards/b/v/', { ...board, viewId: 'v' }],
    ['/w/t/boards/b/v/c', { ...board, viewId: 'v', cardId: 'c' }],
    // What the address encodes is decoded, and what does not decode is kept.
    ['/w/a%2Fb/boards/a%20b', { kind: 'board', workspaceId: 'a/b', boardId: 'a b' }],
    ['/w/t/boards/%E0%A4%A', { ...board, boardId: '%E0%A4%A' }],
    // A public link: the board, a view and a card, and the read token.
    [
      '/base/shared/b/v/c?r=tok',
      { kind: 'shared', boardId: 'b', viewId: 'v', cardId: 'c', readToken: 'tok' },
      'base',
    ],
    ['/shared/b?r=a%2Fb', { kind: 'shared', boardId: 'b', readToken: 'a/b' }],
    ['/org/o', { kind: 'org', orgId: 'o' }],
    ['/app/org/o', { kind: 'org', orgId: 'o' }, 'app'],
    ['/admin', { kind: 'operatorAdmin' }],
    ['/app/admin', { kind: 'operatorAdmin' }, 'app'],
    // A trip at its note and pane; a pane it has not is the notes.
    ['/w/t/trips/x', trip],
    ['/w/t/trips/x?note=n&tab=money', { ...trip, tripTab: 'money', tripNote: 'n' }],
    ['/w/t/trips/x?tab=bookings', trip],
    // A diary at a day of the year; a day no year has is the page's to say is not found.
    ['/w/me/diaries/d', diary],
    ['/w/me/diaries/d/11-21', { ...diary, monthDay: '11-21' }],
    ['/w/me/diaries/d/13-40', { ...diary, monthDay: '13-40' }],
    ['/w/me/diaries/d/11-21?year=2024', { ...diary, monthDay: '11-21', year: '2024' }],
    ['/w/me/diaries/d?year=2024', diary],
    ['/w/ws/courses/c1', course],
    ['/w/ws/courses/c1/u1', { ...course, unitId: 'u1' }],
    [
      '/w/ws/courses/c1?tab=meetings&meeting=m1',
      { ...course, courseTab: 'meetings', meetingId: 'm1' },
    ],
    ['/w/ws/courses/c1?tab=exams&meeting=m1', { ...course, courseTab: 'exams' }],
    ['/w/ws/courses/c1?tab=other', course],
  ])('reads %s', (address, route, base) => {
    expect(read(address, base)).toEqual(route);
  });

  it.each(['', '?year=', '?year=abc', '?year=0000', '?year=20250', '?year=-1'])(
    'takes no year of a diary day from "%s"',
    (query) => {
      const day = parseRoute('/w/me/diaries/d/11-21', '', query);
      expect(day).toEqual({ ...diary, monthDay: '11-21' });
      expect(day.kind === 'diary' ? day.year : '').toBeUndefined();
    },
  );

  it.each([
    ['/shared/b'],
    ['/shared/b?r='],
    ['/shared?r=t'],
    ['/shared/b/v/c/x?r=t'],
    ['/org'],
    ['/org/o/w'],
    ['/admin/users'],
    ['/w/t/trips'],
    ['/w/t/trips/x/more'],
    ['/w/t/trips/x/more/still'],
    ['/w/ws/courses/c1/u1/extra'],
    ['/login'],
    ['/w'],
    ['/w/t/bord/b'],
    ['/w/t/boards/b/v/c/more'],
    // The old address of a card.
    [['', 'board', 'b', 'v', 'c'].join('/')],
    // Outside of the base path.
    ['/elsewhere/w/t/boards/b', 'app'],
    ['/appx/w/t/boards/b', 'app'],
  ])('does not know %s', (address, base = '') => {
    const route = read(address, base);
    expect(route.kind).toBe('unknown');
    // A public link that is not whole is still one, and asks nobody to sign in.
    expect(isSharedRoute(route)).toBe(address.startsWith('/shared'));
  });

  it('knows a public link from an address of the app', () => {
    expect(isSharedRoute(read('/shared/b?r=tok'))).toBe(true);
    expect(isSharedRoute(read('/w/t'))).toBe(false);
  });
});

describe('writing an address', () => {
  it.each([
    '/',
    '/w/t',
    '/w/t/boards/b',
    '/w/t/boards/b/v',
    '/w/t/boards/b/v/c',
    '/w/a%2Fb/boards/a%20b%3F/v%23',
    '/admin',
    '/w/t/trips/x?note=n&tab=map',
    '/w/me/diaries/d',
    '/w/me/diaries/d/02-29',
    '/w/me/diaries/d/11-21?year=2024',
    '/w/ws/courses/c1',
    '/w/ws/courses/c1/u1',
    '/w/ws/courses/c2?tab=meetings&meeting=m1',
  ])('%s is the reverse of reading it', (address) => {
    expect(routePath(read(address), '')).toBe(address);
  });

  const shared = { boardId: 'b', viewId: 'v', readToken: 't/1' };
  it.each<[string, Parameters<typeof routePath>[0], string]>([
    ['/app/w/t/boards/b/v', { workspaceId: 't', boardId: 'b', viewId: 'v' }, 'app'],
    ['/app/', {}, 'app'],
    ['/base/shared/b/v?r=t%2F1', shared, 'base'],
    ['/shared/b/v/c?r=t%2F1', { ...shared, cardId: 'c' }, ''],
    ['/shared/b/v?r=t%2F1', { ...shared, workspaceId: 'w' }, ''],
    ['/app/org/o%201', { orgId: 'o 1' }, 'app'],
    ['/app/admin', { operatorAdmin: true }, 'app'],
    ['/w/t/trips/x?note=n&tab=map', { ...trip, tripTab: 'map', tripNote: 'n' }, ''],
    // What has nothing to stand under is dropped: a card without a view, a board without a
    // workspace, a year without a day, a unit without a course.
    ['/w/t/boards/b', { workspaceId: 't', boardId: 'b', cardId: 'c' }, ''],
    ['/', { boardId: 'b', viewId: 'v' }, ''],
    ['/w/me/diaries/d', { workspaceId: 'me', diaryId: 'd', year: '2024' }, ''],
    ['/w/ws', { workspaceId: 'ws', unitId: 'u1' }, ''],
  ])('writes %s', (address, route, base) => {
    expect(routePath(route, base)).toBe(address);
  });

  it('compares the read token of a public link on go()', () => {
    history.replaceState(null, '', '/shared/b/v?r=tok1');
    new Router('').go({ boardId: 'b', viewId: 'v', readToken: 'tok2' });
    expect(shown()).toBe('/shared/b/v?r=tok2');
  });
});

describe('a secret in an address', () => {
  it('strips /invite/<token> from the URL immediately and restores from sessionStorage on reload', () => {
    sessionStorage.clear();
    history.replaceState(null, '', '/invite/secret-token');
    expect(read(location.pathname)).toEqual({ kind: 'invite', invitation: 'secret-token' });
    expect(takeInviteToken('secret-token', '/invite')).toBe('secret-token');
    expect(location.pathname).toBe('/invite');

    expect(read(location.pathname)).toEqual({ kind: 'invite' });
    expect(takeInviteToken(undefined, '/invite')).toBe('secret-token');
    forgetInviteToken();
    expect(takeInviteToken(undefined, '/invite')).toBe('');

    // The router itself strips it on construction (S10).
    history.replaceState(null, '', '/invite/router-secret');
    const router = new Router('');
    expect(location.pathname).toBe('/invite');
    expect(router.route).toEqual({ kind: 'invite' });
    expect(router.invitation).toBe('router-secret');
    forgetInviteToken();
  });

  it('strips an auth #hash token on construction (S10), and at each link opened later', () => {
    const router = listening('/verify-email#verify-secret');
    const seen: string[] = [];
    const off = router.onFragment(({ token }) => {
      seen.push(token);
    });
    expect(router.route).toEqual({ kind: 'emailVerify' });
    expect(router.fragment).toEqual({ token: 'verify-secret' });
    expect(location.hash).toBe('');
    expect(readFragmentToken('verify-email')).toBe('verify-secret');

    // Same-document fragment navigation fires popstate BEFORE hashchange in HTML5: the router
    // captures and strips once, and notifies once. The same link opened again is a new
    // fragment object too, so that {#key} remounts.
    for (const opened of [['second-secret'], ['second-secret', 'second-secret']]) {
      const before = router.fragment;
      history.pushState(null, '', '/verify-email#second-secret');
      window.dispatchEvent(new PopStateEvent('popstate'));
      window.dispatchEvent(new HashChangeEvent('hashchange'));
      expect(location.hash).toBe('');
      expect(router.fragment).toEqual({ token: 'second-secret' });
      expect(router.fragment).not.toBe(before);
      expect(seen).toEqual(opened);
    }
    off();
    forgetFragmentToken('verify-email');
  });
});

describe('the address of a diary', () => {
  it('builds entry search routes with ?year=YYYY and follows popstate across years', () => {
    const router = listening('/w/me/diaries/d/11-21');
    const [containerId, workspaceId] = ['d', 'me'];
    const hit = { kind: 'entry' as const, id: 'e1', containerId, workspaceId, title: '2024-11-21' };
    const fields = { workspaceId, diaryId: 'd', monthDay: '11-21', year: '2024' };
    expect(routeOfPlace(router, hit)).toEqual(fields);
    expect(router.href(routeOfPlace(router, hit))).toBe('/w/me/diaries/d/11-21?year=2024');
    goToPlace(router, hit);
    expect(shown()).toBe('/w/me/diaries/d/11-21?year=2024');
    expect(router.route).toMatchObject({ kind: 'diary', year: '2024' });
    router.openDay('11-21');
    expect(shown()).toBe('/w/me/diaries/d/11-21');
    expect(router.route).toEqual({ ...diary, monthDay: '11-21' });
    history.replaceState(null, '', '/w/me/diaries/d/11-21?year=2023');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(router.route).toMatchObject({ kind: 'diary', year: '2023' });
  });

  it('is the address of a diary in the sidebar, and its diary the container shown', () => {
    expect(placeRoute({ id: 'd', workspaceId: 'me', kind: 'diary' })).toEqual(diary);
    expect(shownContainerId(read('/w/me/diaries/d/11-21'))).toBe('d');
  });

  it('goes from day to day, the diary kept, and back to the day before', () => {
    const router = listening('/w/me/diaries/d/11-21');
    const before = history.length;
    router.openDay('11-22');
    expect(router.route).toEqual({ ...diary, monthDay: '11-22' });
    expect(location.pathname).toBe('/w/me/diaries/d/11-22');
    expect(history.length).toBe(before + 1);
    router.openDay('11-23', { replace: true });
    expect(history.length).toBe(before + 1);
    history.replaceState(null, '', '/w/me/diaries/d/11-21');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(router.route).toMatchObject({ kind: 'diary', monthDay: '11-21' });
  });
});

describe('the address of a course', () => {
  it('places courses in the sidebar, resolves shownContainerId, and navigates units and search hits', () => {
    expect(placeRoute({ id: 'c1', workspaceId: 'ws', kind: 'course' })).toEqual(course);
    expect(shownContainerId(read('/w/ws/courses/c1/u1'))).toBe('c1');

    const router = listening('/w/ws/courses/c1');
    const before = history.length;
    router.openUnit('u1');
    expect(router.route).toEqual({ ...course, unitId: 'u1' });
    expect(location.pathname).toBe('/w/ws/courses/c1/u1');
    expect(history.length).toBe(before + 1);
    router.openUnit('u2', { replace: true });
    expect(router.route).toEqual({ ...course, unitId: 'u2' });
    expect(history.length).toBe(before + 1);

    const there = { workspaceId: 'ws', courseId: 'c2' };
    const inCourse = { containerId: 'c2', workspaceId: 'ws' };
    const unit = { kind: 'unit' as const, id: 'u9', ...inCourse, title: 'Lesson 9' };
    expect(routeOfPlace(router, unit)).toEqual({ ...there, unitId: 'u9' });
    goToPlace(router, unit);
    expect(location.pathname).toBe('/w/ws/courses/c2/u9');
    expect(router.route).toEqual({ kind: 'course', ...there, unitId: 'u9' });

    const meeting = { kind: 'meeting' as const, id: 'm42', ...inCourse, title: 'Weekly Sync' };
    const fields = { ...there, courseTab: 'meetings', meetingId: 'm42' };
    expect(routeOfPlace(router, meeting)).toEqual(fields);
    goToPlace(router, meeting);
    expect(shown()).toBe('/w/ws/courses/c2/u9?tab=meetings&meeting=m42');
    router.openCourseTab('exams');
    expect(shown()).toBe('/w/ws/courses/c2/u9?tab=exams');
    router.openCourseTab('units');
    expect(shown()).toBe('/w/ws/courses/c2/u9');
  });
});

describe('the base path', () => {
  it.each([
    ['boards', '/boards'],
    ['boards', '/boards/'],
    ['', ''],
    // Nobody filled the placeholder in, or the element is missing.
    ['', '{{.BaseURL}}'],
    ['', undefined],
  ])('is "%s" where the server wrote "%s" into the page', (base, content) => {
    const page = document.implementation.createHTMLDocument('');
    if (content !== undefined) {
      const meta = page.createElement('meta');
      meta.setAttribute('name', 'fvoci:base');
      meta.setAttribute('content', content);
      page.head.append(meta);
    }
    expect(readBasePath(page)).toBe(base);
  });
});

describe('moving about', () => {
  beforeEach(() => {
    history.replaceState(null, '', '/w/t/boards/b/v');
  });

  it('starts from the address the page was loaded on', () => {
    expect(new Router('').route).toEqual({ ...board, viewId: 'v' });
  });

  it('stacks card navigation on the same board by default and supports explicit replace', () => {
    const router = new Router('');
    const before = history.length;
    const check = (cardId: string, depth: number): void => {
      expect(location.pathname).toBe(`/w/t/boards/b/v/${cardId}`);
      expect(history.length).toBe(before + depth);
    };
    router.openCard('c1');
    check('c1', 1);
    router.openCard('c2');
    check('c2', 2);
    // Explicit replacement (e.g. duplicating a card) keeps the current depth.
    router.openCard('c3', { replace: true });
    check('c3', 2);
    // Re-opening the same card is a no-op.
    router.openCard('c3');
    check('c3', 2);
  });

  it('steps through stacked cards on Back/Forward and exits the whole stack on closeCard()', async () => {
    const router = listening();
    const check = (cardId: string): void => {
      expect(location.pathname).toBe(`/w/t/boards/b/v/${cardId}`);
      expect(cardIdOf(router.route)).toBe(cardId);
    };
    router.openCard('c1');
    router.openCard('c2');
    check('c2');
    await back();
    check('c1');
    await forward();
    check('c2');
    await popped(() => {
      router.closeCard();
      expect(cardIdOf(router.route)).toBeUndefined();
    });
    expect(location.pathname).toBe('/w/t/boards/b/v');
  });

  it('closes a deep-linked card plus stacked subcard without leaving orphan card entries', async () => {
    history.replaceState(null, '', '/today');
    history.pushState(null, '', '/w/t/boards/b/v/c1');
    const router = listening();
    router.openCard('c2');
    expect(location.pathname).toBe('/w/t/boards/b/v/c2');
    await popped(() => {
      router.closeCard();
      expect(cardIdOf(router.route)).toBeUndefined();
    });
    await Promise.resolve();
    expect(location.pathname).toBe('/w/t/boards/b/v');

    // One Back goes straight to /today without resurrecting c1 or c2.
    await back();
    expect(location.pathname).toBe('/today');
    expect(router.route).toEqual({ kind: 'todayHub' });
  });

  it('closes a card it was loaded on by replacing the address', () => {
    history.replaceState(null, '', '/w/t/boards/b/v/c');
    const router = new Router('');
    const before = history.length;
    router.closeCard();
    expect(location.pathname).toBe('/w/t/boards/b/v');
    expect(history.length).toBe(before);
    expect(cardIdOf(router.route)).toBeUndefined();
  });

  it('preserves workspace context on /today and /me/time and board search across Back/Forward', async () => {
    const router = listening('/w/ws-a/boards/b1/v1', 'user-1');
    router.setBoardSearch('needle');
    expect(router.boardSearch).toBe('needle');
    expect(router.boardSearchUser).toBe('user-1');

    router.go({ todayHub: true });
    expect(router.boardSearch).toBe('');
    expect(router.boardSearchUser).toBeUndefined();
    expect(router.historyWorkspaceId).toBe('ws-a');
    expect(router.historyWorkspaceUserId).toBe('user-1');
    expect(kept().fvociWorkspaceId).toBe('ws-a');

    router.go({ workspaceId: 'ws-b', boardId: 'b2', viewId: 'v2', cardId: 'c2' });
    expect(router.historyWorkspaceId).toBeUndefined();

    await back();
    expect(router.route).toEqual({ kind: 'todayHub' });
    expect(router.historyWorkspaceId).toBe('ws-a');

    await back();
    const start = { kind: 'board', workspaceId: 'ws-a', boardId: 'b1', viewId: 'v1' };
    expect(router.route).toEqual(start);
    expect(router.boardSearch).toBe('needle');
    expect(router.boardSearchUser).toBe('user-1');
    expect(kept().fvociBoardSearch).toBe('needle');
    expect(kept().fvociBoardSearchUser).toBe('user-1');
  });

  it('coalesces board search replaceState writes, flushes on pagehide, and survives throttled SecurityError (SF-1)', () => {
    vi.useFakeTimers();
    onTestFinished(() => {
      vi.useRealTimers();
    });
    const router = listening(undefined, 'user-1');
    const replaceSpy = vi.spyOn(history, 'replaceState');
    try {
      const alphabet = 'abcdefghijklmnopqrstuvwxyz';
      for (let i = 1; i <= 26; i += 1) router.setBoardSearch(alphabet.slice(0, i));
      for (let i = 25; i >= 0; i -= 1) router.setBoardSearch(alphabet.slice(0, i));
      // 52 keystrokes must not stamp synchronously on every input event.
      expect(replaceSpy).not.toHaveBeenCalled();
      vi.advanceTimersByTime(349);
      expect(replaceSpy).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(replaceSpy).toHaveBeenCalledTimes(1);

      // pagehide flushes a pending search query immediately.
      router.setBoardSearch('flushed-on-hide');
      expect(replaceSpy).toHaveBeenCalledTimes(1);
      window.dispatchEvent(new Event('pagehide'));
      expect(replaceSpy).toHaveBeenCalledTimes(2);
      expect(kept().fvociBoardSearch).toBe('flushed-on-hide');

      // When the browser rate-limits replaceState with SecurityError, input and openView still work.
      replaceSpy.mockImplementation(() => {
        throw new DOMException('replaceState() more than 100 times', 'SecurityError');
      });
      expect(() => {
        router.setBoardSearch('throttled-query');
        vi.advanceTimersByTime(400);
      }).not.toThrow();
      expect(router.boardSearch).toBe('throttled-query');

      router.setBoardSearch('before-view-switch');
      expect(() => {
        router.openView('v2');
      }).not.toThrow();
      expect(location.pathname).toBe('/w/t/boards/b/v2');
      expect(router.route).toMatchObject({ kind: 'board', viewId: 'v2' });
    } finally {
      replaceSpy.mockRestore();
    }
  });

  it('preserves board search and history.length when closing a board-origin card directly or after Back/Forward (M9/Q1)', async () => {
    const router = listening(undefined, 'user-1');
    const onTheBoard = (length: number): void => {
      expect(location.pathname).toBe('/w/t/boards/b/v');
      expect(history.length).toBe(length);
      expect(router.boardSearch).toBe('Alpha');
      expect(router.boardSearchUser).toBe('user-1');
      expect(kept().fvociBoardSearch).toBe('Alpha');
    };
    const close = (): Promise<void> =>
      popped(() => {
        router.closeCard();
      });
    router.setBoardSearch('Alpha');
    router.openCard('c1');
    const lengthWithCard = history.length;

    // Direct close from board-origin card steps back onto the original board entry without replaceState.
    const replaceSpy = vi.spyOn(history, 'replaceState');
    await close();
    expect(replaceSpy).not.toHaveBeenCalled();
    replaceSpy.mockRestore();
    onTheBoard(lengthWithCard);

    // Re-open, step Back -> Forward, then closeCard(): board search and history.length remain intact.
    router.openCard('c1');
    const lengthAfterReopen = history.length;
    await back();
    expect(router.boardSearch).toBe('Alpha');
    await forward();
    expect(cardIdOf(router.route)).toBe('c1');
    await close();
    onTheBoard(lengthAfterReopen);
  });

  it.each(['t', 't2'])(
    'drops the view and the card when another board is opened, at its address in the workspace %s',
    (workspaceId) => {
      const router = new Router('');
      router.openCard('c');
      expect(cardIdOf(router.route)).toBe('c');
      router.openContainer({ id: 'other', workspaceId, kind: 'board' });
      expect(location.pathname).toBe(`/w/${workspaceId}/boards/other`);
      expect(router.route).toEqual({ kind: 'board', workspaceId, boardId: 'other' });
    },
  );

  it.each([
    ['board', { boardId: 'x9' }, '/w/ws/boards/x9'],
    ['wiki', { wikiId: 'x9' }, '/w/ws/wikis/x9'],
    ['course', { courseId: 'x9' }, '/w/ws/courses/x9'],
    ['diary', { diaryId: 'x9' }, '/w/ws/diaries/x9'],
  ] as const)('routes the place of a %s to its own kind of address', (containerKind, id, path) => {
    const router = new Router('');
    const place = {
      kind: 'container' as const,
      id: 'x9',
      containerId: 'x9',
      containerKind,
      workspaceId: 'ws',
    };
    expect(routeOfPlace(router, place)).toEqual({ workspaceId: 'ws', ...id });
    expect(router.href(routeOfPlace(router, place))).toBe(path);
    goToPlace(router, place);
    expect(location.pathname).toBe(path);
    expect(router.route).toEqual({ kind: containerKind, workspaceId: 'ws', ...id });
  });

  it('keeps the workspace when another view is opened', () => {
    new Router('').openView('v2');
    expect(location.pathname).toBe('/w/t/boards/b/v2');
  });

  it('follows back and forward to another workspace', () => {
    const router = listening();
    history.pushState(null, '', '/w/t2/boards/x');
    window.dispatchEvent(new PopStateEvent('popstate'));
    expect(router.route).toEqual({ kind: 'board', workspaceId: 't2', boardId: 'x' });
  });

  it('makes links that keep the base path', () => {
    const card = { workspaceId: 't', boardId: 'b', viewId: 'v', cardId: 'c' };
    expect(new Router('app').href(card)).toBe('/app/w/t/boards/b/v/c');
  });

  it('clears diaryReach and diaryOpenYear from history.state on same-path diary navigation (R2-SF-1)', () => {
    const opened = { fvociDiaryReach: 2024, fvociDiaryOpenYear: '2024' };
    history.replaceState(opened, '', '/w/me/diaries/d/11-21');
    const router = listening();
    // Simulate opening inline past year 2024 on 11-21.
    router.setDiaryReach(2024);
    router.setDiaryOpenYear('2024');
    expect(kept()).toMatchObject(opened);

    // Same-path navigation (e.g. clicking Today or picking today from calendar) clears both.
    router.openDay('11-21');
    expect(router.diaryOpenYear).toBeUndefined();
    expect(router.diaryReach).toBeUndefined();
    expect(kept().fvociDiaryOpenYear).toBeUndefined();
    expect(kept().fvociDiaryReach).toBeUndefined();
  });

  it.each([
    ['of somebody else', 'ws-foreign', 'user-a', false],
    ['of nobody', 'ws-unowned', undefined, false],
    ['of the reader', 'ws-own', 'user-b', true],
  ])(
    'never launders a fvociWorkspaceId that is not the reader’s across /today <-> /me/time (R2-SF-2): one %s',
    (_, fvociWorkspaceId, fvociWorkspaceUserId, own) => {
      history.replaceState({ fvociWorkspaceId, fvociWorkspaceUserId }, '', '/today');
      const router = new Router('');
      router.setActiveUser('user-b');
      router.go({ meTime: true });
      const [workspaceId, userId] = own ? [fvociWorkspaceId, fvociWorkspaceUserId] : [];
      expect(router.historyWorkspaceId).toBe(workspaceId);
      expect(router.historyWorkspaceUserId).toBe(userId);
      expect(kept().fvociWorkspaceId).toBe(workspaceId);
      expect(kept().fvociWorkspaceUserId).toBe(userId);
    },
  );

  it('preserves unflushed debounced board search edits across Back/Forward popstate within 350ms', async () => {
    const router = listening('/w/ws/boards/b1/v1', 'user-1');
    router.openView('v2');
    // Type a search query and immediately press Back BEFORE the 350ms debounce fires.
    router.setBoardSearch('unflushed-query', 'user-1');
    expect(kept().fvociBoardSearch).toBeUndefined();
    await back();
    expect(router.route).toMatchObject({ kind: 'board', viewId: 'v1' });
    expect(router.boardSearch).toBe('');

    // Forward returns to v2 with the unflushed search restored and persisted into history.state.
    await forward();
    expect(router.route).toMatchObject({ kind: 'board', viewId: 'v2' });
    expect(router.boardSearch).toBe('unflushed-query');
    expect(router.boardSearchUser).toBe('user-1');
    expect(kept().fvociBoardSearch).toBe('unflushed-query');

    // Clearing search then immediately going Back and Forward also preserves the cleared state.
    router.setBoardSearch('', 'user-1');
    await back();
    await forward();
    expect(router.boardSearch).toBe('');
    expect(kept().fvociBoardSearch).toBeUndefined();
  });

  it('starts at initialRoute and stays in memory without touching history or location when memory is true', () => {
    const page = '/storybook/iframe.html?id=example--story';
    history.replaceState({ kept: true }, '', page);
    const spies = (['pushState', 'replaceState', 'back'] as const).map((name) =>
      vi.spyOn(history, name),
    );
    const untouched = (): void => {
      expect(shown()).toBe(page);
      expect(history.state).toEqual({ kept: true });
      for (const spy of spies) expect(spy).not.toHaveBeenCalled();
    };
    try {
      const router = new Router('', { initialRoute: { kind: 'todayHub' }, memory: true });
      expect(router.route).toEqual({ kind: 'todayHub' });
      untouched();

      const stop = router.listen();
      router.rememberHistoryWorkspace('ws-team', 'user-1');
      expect(router.historyWorkspaceId).toBe('ws-team');
      expect(router.historyWorkspaceUserId).toBe('user-1');

      const onBoard = { workspaceId: 'ws-team', boardId: 'board-1', viewId: 'view-1' };
      router.go(onBoard);
      expect(router.route).toEqual({ kind: 'board', ...onBoard });
      router.setBoardSearch('roadmap', 'user-1');
      expect(router.boardSearch).toBe('roadmap');
      router.openCard('card-1');
      expect(router.route).toMatchObject({ kind: 'board', cardId: 'card-1' });
      router.closeCard();
      expect(router.route).toEqual({ kind: 'board', ...onBoard });
      router.go({ workspaceId: 'ws-personal', diaryId: 'd-1', monthDay: '11-13' });
      router.setDiaryReach(2024);
      router.setDiaryOpenYear('2024');
      expect(router.diaryReach).toBe(2024);
      expect(router.diaryOpenYear).toBe('2024');
      router.restart({ kind: 'todayHub' });
      expect(router.route).toEqual({ kind: 'todayHub' });
      expect(router.historyWorkspaceId).toBeUndefined();
      expect(router.historyWorkspaceUserId).toBeUndefined();
      expect(router.boardSearch).toBe('');
      expect(router.boardSearchUser).toBeUndefined();
      expect(router.diaryReach).toBeUndefined();
      expect(router.diaryOpenYear).toBeUndefined();
      stop();
      untouched();
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
  });
});

describe('the language', () => {
  const browser = matchLocale(navigator.languages[0] ?? '') ?? 'en';

  it.each([
    ['ko-KR', 'ko'],
    ['KO-kr', 'ko'],
    ['en-GB', 'en'],
    ['EN-us', 'en'],
    ['ja-JP', undefined],
    ['xx-YY', undefined],
  ])('finds the closest set of messages for %s', (asked, found) => {
    expect(matchLocale(asked)).toBe(found);
  });

  // Auto, and one there is no set for, is as the browser asks.
  it.each([
    ['ko', 'ko'],
    ['ko-KR', 'ko'],
    ['en-GB', 'en'],
    ['de-AT', browser],
    ['auto', browser],
    ['xx', browser],
  ])('shows the account setting %s in its closest set', (setting, shownIn) => {
    expect(localeOfSetting(setting)).toBe(shownIn);
  });
});
