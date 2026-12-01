/**
 * Back/forward (`popstate`) context preservation across non-workspace routes
 * (`/today`, `/me/time`), board view search, diary past-year expansion, wiki
 * body-versions cleanup, course tabs/units, and card dialog focus.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync, tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import BoardPage from '../../../src/app/BoardPage.svelte';
import CoursePage from '../../../src/app/CoursePage.svelte';
import DiaryPage from '../../../src/app/DiaryPage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import WikiPage from '../../../src/app/WikiPage.svelte';
import CardDialog from '$lib/features/card/CardDialog.svelte';
import type { WorkspaceInfo } from '$lib/state/index.ts';

import { openFirstBoard, setup, text } from '../../state/support.ts';
import { mountFollowAddress } from './follow-address-host.svelte.ts';

async function stepHistory(direction: 'back' | 'forward'): Promise<void> {
  await new Promise<void>((resolve) => {
    window.addEventListener(
      'popstate',
      () => {
        resolve();
      },
      { once: true },
    );
    if (direction === 'back') history.back();
    else history.forward();
  });
}

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  cleanup();
});

describe('non-workspace routes (/today, /me/time) workspace context restoration', () => {
  it('restores workspace A on Back to /today and /me/time after visiting workspace B', async () => {
    const made = setup();
    await made.workspace.load();
    const workspaces = await made.backend.workspaces();
    const wsA = workspaces.find((one) => one.kind !== 'personal');
    const wsB = workspaces.find((one) => one.kind === 'personal');
    if (!wsA || !wsB) throw new Error('expected two workspaces in seed');

    history.replaceState(null, '', `/w/${wsA.id}`);
    const router = new Router('');
    const stopRouter = router.listen();
    const stopFollow = mountFollowAddress(router, made.workspace);
    try {
      flushSync();
      expect(made.workspace.info?.id).toBe(wsA.id);

      // Move to /today from wsA: stamps wsA without adding extra entries.
      const beforeToday = history.length;
      router.go({ todayHub: true });
      flushSync();
      expect(history.length).toBe(beforeToday + 1);
      expect(location.pathname).toBe('/today');
      expect((history.state as Record<string, unknown> | null)?.fvociWorkspaceId).toBe(wsA.id);

      // Cross-workspace jump into wsB.
      router.go({ workspaceId: wsB.id });
      flushSync();
      await waitFor(() => {
        expect(made.workspace.info?.id).toBe(wsB.id);
      });

      // Back to /today restores wsA.
      await stepHistory('back');
      flushSync();
      await waitFor(() => {
        expect(location.pathname).toBe('/today');
        expect(made.workspace.info?.id).toBe(wsA.id);
      });

      // Same contract for /me/time.
      router.go({ meTime: true });
      flushSync();
      expect((history.state as Record<string, unknown> | null)?.fvociWorkspaceId).toBe(wsA.id);
      router.go({ workspaceId: wsB.id });
      flushSync();
      await waitFor(() => {
        expect(made.workspace.info?.id).toBe(wsB.id);
      });

      await stepHistory('back');
      flushSync();
      await waitFor(() => {
        expect(location.pathname).toBe('/me/time');
        expect(made.workspace.info?.id).toBe(wsA.id);
      });
    } finally {
      stopFollow();
      stopRouter();
    }
  });

  it('stamps an open workspace via replaceState on direct /today visit without growing history', async () => {
    const made = setup();
    await made.workspace.load();
    const activeId = made.workspace.info?.id;
    if (!activeId) throw new Error('expected active workspace');

    history.replaceState(null, '', '/today');
    const before = history.length;
    const router = new Router('');
    const stopFollow = mountFollowAddress(router, made.workspace);
    try {
      flushSync();
      expect(history.length).toBe(before);
      expect((history.state as Record<string, unknown> | null)?.fvociWorkspaceId).toBe(activeId);
    } finally {
      stopFollow();
    }
  });

  it('refuses to restore locked, foreign-account, or signed-out workspace context on /today', async () => {
    const made = setup();
    await made.workspace.load();
    const workspaces = await made.backend.workspaces();
    const wsA = workspaces.find((one) => one.kind !== 'personal');
    const wsB = workspaces.find((one) => one.kind === 'personal');
    if (!wsA || !wsB) throw new Error('expected two workspaces in seed');

    await made.workspace.enter(wsB.id);
    const enterSpy = vi.spyOn(made.workspace, 'enter');

    // 1. Locked workspace (`ssoRequired: true`) must never be restored.
    made.workspace.workspaces = made.workspace.workspaces.map((one): WorkspaceInfo =>
      one.id === wsA.id ? { ...one, ssoRequired: true } : one,
    );
    history.replaceState(
      { fvociWorkspaceId: wsA.id, fvociWorkspaceUserId: made.workspace.me?.id },
      '',
      '/today',
    );
    const router = new Router('');
    const stopRouter = router.listen();
    const stopFollow = mountFollowAddress(router, made.workspace);
    try {
      flushSync();
      expect(enterSpy).not.toHaveBeenCalledWith(wsA.id, expect.anything());
      expect(made.workspace.info?.id).toBe(wsB.id);

      // 2. Unlock wsA, but stamp a different user's ID in history.state: must never restore.
      made.workspace.workspaces = made.workspace.workspaces.map((one): WorkspaceInfo =>
        one.id === wsA.id ? { ...one, ssoRequired: false } : one,
      );
      history.pushState(
        { fvociWorkspaceId: wsA.id, fvociWorkspaceUserId: 'another-account' },
        '',
        '/today',
      );
      window.dispatchEvent(new PopStateEvent('popstate'));
      flushSync();
      expect(enterSpy).not.toHaveBeenCalledWith(wsA.id, expect.anything());
      expect(made.workspace.info?.id).toBe(wsB.id);

      // 3. Signed out: must never restore.
      made.workspace.status = 'signedOut';
      history.pushState(
        { fvociWorkspaceId: wsA.id, fvociWorkspaceUserId: made.workspace.me?.id },
        '',
        '/today',
      );
      window.dispatchEvent(new PopStateEvent('popstate'));
      flushSync();
      expect(enterSpy).not.toHaveBeenCalledWith(wsA.id, expect.anything());
    } finally {
      stopFollow();
      stopRouter();
    }
  });

  it('restores workspace A on Back between two /today entries with different workspace contexts', async () => {
    const made = setup();
    await made.workspace.load();
    const workspaces = await made.backend.workspaces();
    const wsA = workspaces.find((one) => one.kind !== 'personal');
    const wsB = workspaces.find((one) => one.kind === 'personal');
    if (!wsA || !wsB) throw new Error('expected two workspaces in seed');

    history.replaceState(
      { fvociWorkspaceId: wsA.id, fvociWorkspaceUserId: made.workspace.me?.id },
      '',
      '/today',
    );
    history.pushState(
      { fvociWorkspaceId: wsB.id, fvociWorkspaceUserId: made.workspace.me?.id },
      '',
      '/today',
    );
    const router = new Router('');
    const stopRouter = router.listen();
    const stopFollow = mountFollowAddress(router, made.workspace);
    try {
      flushSync();
      await waitFor(() => {
        expect(made.workspace.info?.id).toBe(wsB.id);
      });

      await stepHistory('back');
      flushSync();
      await waitFor(() => {
        expect(location.pathname).toBe('/today');
        expect(made.workspace.info?.id).toBe(wsA.id);
      });
    } finally {
      stopFollow();
      stopRouter();
    }
  });
});

describe('BoardPage view search history preservation', () => {
  it('restores board search on Back from another container and clears it on view switch', async () => {
    const { workspace, world } = await openFirstBoard();
    const wsId = world.workspace.id;
    const board = workspace.board;
    if (!board) throw new Error('expected open board');
    const view1 = board.orderedViews[0];
    if (!view1) throw new Error('expected first view');
    const view2 = await board.createView({
      title: 'Second view',
      fields: view1.fields,
    });
    if (!view2) throw new Error('expected second view');

    history.replaceState(null, '', `/w/${wsId}/boards/${board.boardId}/${view1.id}`);
    const router = new Router('');
    const stopRouter = router.listen();
    const rendered = render(BoardPage, { workspace, router });
    try {
      await screen.findByTestId('board-page');
      const searchToggle = screen.getByTestId('view-header').querySelector('[data-tool="search"]');
      if (!(searchToggle instanceof HTMLElement)) throw new Error('missing search toggle');
      await fireEvent.click(searchToggle);
      const input = screen.getByTestId('view-search').querySelector('input');
      if (!(input instanceof HTMLInputElement)) throw new Error('missing search input');
      await fireEvent.input(input, { target: { value: 'Alpha' } });
      expect(input.value).toBe('Alpha');
      expect((history.state as Record<string, unknown> | null)?.fvociBoardSearch).toBe('Alpha');

      // Navigate away to another route, unmount BoardPage, then go Back and remount.
      router.go({ todayHub: true });
      await waitFor(() => {
        expect(location.pathname).toBe('/today');
      });
      rendered.unmount();

      await stepHistory('back');
      expect(router.route).toEqual({
        kind: 'board',
        workspaceId: wsId,
        boardId: board.boardId,
        viewId: view1.id,
      });
      expect(router.boardSearch).toBe('Alpha');

      const remounted = render(BoardPage, { workspace, router });
      try {
        await screen.findByTestId('board-page');
        const restored = screen.getByTestId('view-search').querySelector('input');
        expect(restored).toHaveValue('Alpha');

        // Switching to another view clears the search query.
        router.openView(view2.id);
        await waitFor(() => {
          expect(router.boardSearch).toBe('');
          expect(location.pathname).toBe(`/w/${wsId}/boards/${board.boardId}/${view2.id}`);
        });
        expect(screen.getByTestId('view-search').querySelector('input')).toHaveValue('');

        // Going Back to view 1 restores its search query again.
        await stepHistory('back');
        await waitFor(() => {
          expect(screen.getByTestId('view-search').querySelector('input')).toHaveValue('Alpha');
        });
      } finally {
        remounted.unmount();
      }
    } finally {
      stopRouter();
    }
  });
});

describe('DiaryPage past-year expansion preservation across Back', () => {
  it('syncs opened past year with ?year=YYYY and history reach, and restores it on Back', async () => {
    // 2026-06-15T12:00:00Z is 2026-06-15 in UTC, Asia/Seoul, and America/New_York.
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-06-15T12:00:00Z'));

    const made = setup();
    await made.workspace.load();
    const ownWs = (await made.backend.workspaces()).find((one) => one.kind === 'personal');
    if (!ownWs) throw new Error('missing personal workspace');
    const diary = await made.backend.diary.createDiary(ownWs.id, { title: 'Journal' });
    await made.workspace.enter(ownWs.id);

    history.replaceState(null, '', `/w/${ownWs.id}/diaries/${diary.id}/06-15`);
    const router = new Router('');
    const stopRouter = router.listen();
    const rendered = render(DiaryPage, { workspace: made.workspace, router });
    try {
      await screen.findByTestId('diary-page');
      const earlierButton = await screen.findByTestId('diary-earlier');
      const beforeOpenPast = history.length;
      await fireEvent.click(earlierButton);

      const pastCell = document.querySelector<HTMLElement>(
        '[data-testid="diary-year"][data-date="2025-06-15"]',
      );
      if (!pastCell) throw new Error('expected 2025-06-15 cell');
      const blankBtn = pastCell.querySelector<HTMLElement>('[data-testid="entry-blank"]');
      if (!blankBtn) throw new Error('expected blank button for 2025-06-15');
      await fireEvent.click(blankBtn);

      await waitFor(() => {
        expect(pastCell).toHaveAttribute('data-open', '');
      });
      // Synced via replaceState (no extra history entry), with ?year=2025 and fvociDiaryReach=2025.
      expect(history.length).toBe(beforeOpenPast);
      expect(location.search).toBe('?year=2025');
      expect((history.state as Record<string, unknown> | null)?.fvociDiaryReach).toBe(2025);

      // Leave the diary completely (unmounting DiaryPage) and return via Back.
      router.go({ todayHub: true });
      await waitFor(() => {
        expect(location.pathname).toBe('/today');
      });
      rendered.unmount();

      await stepHistory('back');
      expect(location.pathname).toBe(`/w/${ownWs.id}/diaries/${diary.id}/06-15`);
      expect(location.search).toBe('?year=2025');

      const remounted = render(DiaryPage, { workspace: made.workspace, router });
      try {
        await screen.findByTestId('diary-page');
        await waitFor(() => {
          const restoredPast = document.querySelector<HTMLElement>(
            '[data-testid="diary-year"][data-date="2025-06-15"]',
          );
          expect(restoredPast).not.toBeNull();
          expect(restoredPast).toHaveAttribute('data-open', '');
        });
      } finally {
        remounted.unmount();
      }
    } finally {
      stopRouter();
    }
  });
});

describe('WikiPage and CoursePage Back/Forward context integrity', () => {
  it('clears BodyVersions state when navigating to another wiki page so Back does not resurrect it', async () => {
    const made = setup();
    await made.workspace.load();
    const wsId = made.world.workspace.id;
    const wiki = await made.backend.wiki.createWiki(wsId, {
      title: 'Handbook',
      visibility: 'open',
    });
    const page1 = await made.backend.wiki.createPage(wiki.id, { title: 'Page One' });
    const page2 = await made.backend.wiki.createPage(wiki.id, { title: 'Page Two' });

    history.replaceState(null, '', `/w/${wsId}/wikis/${wiki.id}/${page1.id}`);
    const router = new Router('');
    const stopRouter = router.listen();
    const view = render(WikiPage, { workspace: made.workspace, router });
    try {
      await waitFor(() => {
        expect(screen.getByTestId('page-menu')).toBeInTheDocument();
      });
      await fireEvent.click(screen.getByTestId('page-menu'));
      const versionsAction = await screen.findByRole('menuitem', { name: /version/iu });
      await fireEvent.click(versionsAction);
      expect(await screen.findByTestId('body-versions')).toBeInTheDocument();

      // Navigating to page 2 while versions was open closes it and clears its state.
      router.openPage(page2.id);
      await waitFor(() => {
        expect(screen.queryByTestId('body-versions')).toBeNull();
        expect(location.pathname).toBe(`/w/${wsId}/wikis/${wiki.id}/${page2.id}`);
      });

      // Returning via Back to page 1 must NOT spontaneously reopen BodyVersions.
      await stepHistory('back');
      await tick();
      await waitFor(() => {
        expect(router.route).toEqual({
          kind: 'wiki',
          workspaceId: wsId,
          wikiId: wiki.id,
          pageId: page1.id,
        });
      });
      expect(screen.queryByTestId('body-versions')).toBeNull();
    } finally {
      view.unmount();
      stopRouter();
    }
  });

  it('preserves course unit and tab (units -> meetings -> exams) across Back/Forward', async () => {
    const made = setup();
    await made.workspace.load();
    const wsId = made.world.workspace.id;
    const course = await made.backend.course.createCourse(wsId, {
      title: 'Algorithms',
      visibility: 'open',
    });
    const u1 = await made.backend.course.createUnit(course.id, { kind: 'unit', title: 'Sorting' });
    const u2 = await made.backend.course.createUnit(course.id, { kind: 'unit', title: 'Graphs' });
    await made.backend.course.patchUnit(course.id, u2.id, {
      body: text('BFS and DFS'),
      readAt: u2.updatedAt,
    });

    history.replaceState(null, '', `/w/${wsId}/courses/${course.id}/${u1.id}`);
    const router = new Router('');
    const stopRouter = router.listen();
    const view = render(CoursePage, { workspace: made.workspace, router });
    try {
      await screen.findByTestId('course-screen');
      router.openUnit(u2.id);
      await waitFor(() => {
        expect(screen.getByTestId('unit-body')).toHaveTextContent('BFS and DFS');
      });

      router.openCourseTab('meetings');
      await waitFor(() => {
        expect(screen.getByTestId('course-tab-meetings')).toHaveAttribute('aria-selected', 'true');
      });
      router.openCourseTab('exams');
      await waitFor(() => {
        expect(screen.getByTestId('course-tab-exams')).toHaveAttribute('aria-selected', 'true');
      });

      await stepHistory('back');
      await waitFor(() => {
        expect(screen.getByTestId('course-tab-meetings')).toHaveAttribute('aria-selected', 'true');
      });

      await stepHistory('back');
      await waitFor(() => {
        expect(screen.getByTestId('unit-body')).toHaveTextContent('BFS and DFS');
      });
      expect(router.route).toMatchObject({ kind: 'course', unitId: u2.id });

      await stepHistory('forward');
      await waitFor(() => {
        expect(screen.getByTestId('course-tab-meetings')).toHaveAttribute('aria-selected', 'true');
      });
    } finally {
      view.unmount();
      stopRouter();
    }
  });
});

describe('CardDialog focus restoration when closing from a subcard', () => {
  it('falls back focus to the root board card when the subcard is not rendered on the board', async () => {
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe(): void {
          return undefined;
        }
        unobserve(): void {
          return undefined;
        }
        disconnect(): void {
          return undefined;
        }
      },
    );
    const { board } = await openFirstBoard();
    const boardView = board.orderedViews[0];
    const [parentCard, childCard] = board.cards;
    if (!parentCard || !childCard) throw new Error('expected at least 2 cards');

    // Only the root parent card is rendered in the board DOM (subcard is hidden/nested).
    const parentEl = document.createElement('button');
    parentEl.setAttribute('data-card', parentCard.id);
    parentEl.tabIndex = 0;
    document.body.append(parentEl);

    let activeCardId: string | undefined = parentCard.id;
    const view = render(CardDialog, {
      board,
      view: boardView,
      cardId: activeCardId,
      cardHref: (id: string) => `/card/${id}`,
      onClose: () => {
        activeCardId = undefined;
      },
    });
    try {
      await screen.findByTestId('card-dialog');
      // Navigate inside the open dialog to the subcard, then close the dialog.
      await view.rerender({ cardId: childCard.id });
      await tick();
      await view.rerender({ cardId: undefined });
      await waitFor(() => {
        expect(document.activeElement).toBe(parentEl);
      });
    } finally {
      view.unmount();
      parentEl.remove();
    }
  });
});
