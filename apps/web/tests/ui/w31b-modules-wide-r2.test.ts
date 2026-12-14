/**
 * Wave 31B-2 R2 regression tests:
 * - WrittenDays + DiaryCalendar: resync re-fetches a previously cached visible month and 24-month eviction protects mounted months
 * - LibraryScreen (<48rem): focus moved into the detail pane during deferred load is not yanked back to Back when load resolves
 * - TodayHubPage / TodayAllView / TodayRoutinesStrip: tri-state routines rail reserves desktop rail while loading,
 *   collapses cleanly when routines confirm empty, and replaces skeleton in place when routines arrive
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Router } from '../../src/app/router.svelte.ts';
import TodayHubPage from '../../src/app/TodayHubPage.svelte';
import WrittenDays from '$lib/features/diary/WrittenDays.svelte';
import LibraryScreen from '$lib/features/library/LibraryScreen.svelte';
import type { CalendarDate } from '$lib/logic/dates.ts';
import type { AccountToday } from '$lib/state/backend.ts';
import { DiaryCalendar } from '$lib/state/diary-calendar.svelte.ts';
import type {
  LibraryApi,
  LibraryItemDetailView,
  LibraryItemView,
} from '$lib/state/library-types.ts';
import type { TodayRoutines } from '$lib/state/routine-types.ts';

import { setup } from '../state/support.ts';

class NoResize {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
}

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', NoResize);
});

afterEach(() => {
  cleanup();
  history.replaceState(null, '', '/');
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

function stubViewportWidth(widthPx: number): void {
  vi.stubGlobal('innerWidth', widthPx);
  vi.stubGlobal(
    'matchMedia',
    vi.fn((query: string) => {
      const minRem = /min-width:\s*([\d.]+)rem/.exec(query);
      const minPx = /min-width:\s*([\d.]+)px/.exec(query);
      const matches = minRem
        ? widthPx >= Number(minRem[1]) * 16
        : minPx
          ? widthPx >= Number(minPx[1])
          : false;
      return {
        matches,
        media: query,
        onchange: null,
        addListener: vi.fn(),
        removeListener: vi.fn(),
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
        dispatchEvent: vi.fn(() => true),
      };
    }),
  );
}

const SAMPLE_PAPER: LibraryItemView = {
  ownerId: 'owner-1',
  libraryId: 'lib-1',
  itemKey: 'KEY002',
  visibility: 'workspace',
  isOwner: true,
  canOpenFile: false,
  title: 'Deferred Detail Focus Stability',
  authors: [{ family: 'Turing', given: 'Alan' }],
  year: 2025,
  pageCount: 8,
  ingestStatus: 'done',
  backlinkCount: 0,
  createdAt: 0,
  updatedAt: 0,
};

function makeDeferredLibraryApi(detailPromise: Promise<LibraryItemDetailView>): LibraryApi {
  return {
    listItems: vi.fn().mockResolvedValue({ items: [SAMPLE_PAPER], total: 1 }),
    getItemDetail: vi.fn().mockReturnValue(detailPromise),
    search: vi.fn().mockResolvedValue({ query: '', hits: [], total: 0 }),
    importBibliography: vi.fn(),
    exportBibliography: vi.fn().mockResolvedValue(new Blob([''])),
    setVisibility: vi.fn(),
    deleteItem: vi.fn(),
    retryIngest: vi.fn(),
    listSimilar: vi.fn().mockResolvedValue({ items: [] }),
    listCardCitations: vi.fn().mockResolvedValue([]),
    createCardCitation: vi.fn(),
    deleteCardCitation: vi.fn(),
    listNotes: vi.fn().mockResolvedValue([]),
    createNote: vi.fn(),
    patchNote: vi.fn(),
    deleteNote: vi.fn(),
    listHighlights: vi.fn().mockResolvedValue([]),
    createHighlight: vi.fn(),
    patchHighlight: vi.fn(),
    deleteHighlight: vi.fn(),
    listBookmarks: vi.fn().mockResolvedValue([]),
    createBookmark: vi.fn(),
    deleteBookmark: vi.fn(),
  } as unknown as LibraryApi;
}

function makeAgendaToday(workspaceId: string): AccountToday {
  return {
    today: '2026-05-10',
    lockedWorkspaceCount: 0,
    cards: [
      {
        workspace: {
          workspaceId,
          workspaceName: 'Workspace',
          orgId: 'org-1',
          orgName: 'Org',
          isPersonal: false,
        },
        boardId: 'b1',
        boardTitle: 'Roadmap',
        boardIcon: '',
        cardId: 'c1',
        cardNumber: 1,
        title: 'Finalize review notes',
        icon: '',
        dueDate: '2026-05-10',
        dueAtMillis: null,
        overdueDays: 0,
        updatedAt: 0,
      },
    ],
    hasMoreCards: false,
    units: [],
    hasMoreUnits: false,
    reviews: [],
    hasMoreReviews: false,
    meetings: [],
    hasMoreMeetings: false,
    trips: [],
    hasMoreTrips: false,
    dueGoalCheckins: [],
    hasMoreDueGoalCheckins: false,
  };
}

describe('DiaryCalendar + WrittenDays resync and eviction safety', () => {
  it('re-fetches a previously cached visible month on resync and protects mounted months from 24-month eviction', async () => {
    const made = setup();
    const ownWs = (await made.backend.workspaces()).find((w) => w.kind === 'personal');
    if (!ownWs) throw new Error('missing personal workspace');
    await made.workspace.enter(ownWs.id);
    const diary = await made.backend.diary.createDiary(ownWs.id, { title: 'Resync Log' });
    const marchDay = '2025-03-15' as CalendarDate;
    const entry = await made.backend.diary.createEntry(diary.id, marchDay);
    await made.backend.diary.patchEntry(diary.id, entry.id, { mood: 'great' });

    const calendar = new DiaryCalendar({ workspace: made.workspace, diaryId: diary.id });
    const daysSpy = vi.spyOn(made.backend.diary, 'days');

    render(WrittenDays, {
      calendar,
      streak: { current: 1, longest: 1 },
      opening: marchDay,
      today: '2026-05-10' as CalendarDate,
      locale: 'en',
      weekStart: 0,
      onPick: vi.fn(),
    });

    const calEl = screen.getByTestId('diary-calendar');
    await waitFor(() => {
      expect(calEl.querySelector('[data-written][data-mood="great"]')).not.toBeNull();
    });

    // Move calendar.month to a different month so March is only a previously cached visible month.
    await calendar.showMonth('2025-05-01' as CalendarDate);
    expect(calendar.month).toBe('2025-05-01');
    const marchReadsBefore = daysSpy.mock.calls.filter((call) => call[1] === '2025-03-01').length;

    // Resync clears cache and only directly refreshes calendar.month (May); WrittenDays must re-fetch March.
    calendar.resync();
    await waitFor(() => {
      const marchReadsAfter = daysSpy.mock.calls.filter((call) => call[1] === '2025-03-01').length;
      expect(marchReadsAfter).toBeGreaterThan(marchReadsBefore);
      expect(calEl.querySelector('[data-written][data-mood="great"]')).not.toBeNull();
    });

    // Loading > 24 other months must not evict the mounted March month from cache.
    for (let index = 0; index < 26; index++) {
      const year = 2022 + Math.floor(index / 12);
      const month = String((index % 12) + 1).padStart(2, '0');
      await calendar.showMonth(`${year}-${month}-01` as CalendarDate);
    }
    expect(calendar.hasMonth('2025-03-01' as CalendarDate)).toBe(true);
    expect(calEl.querySelector('[data-written][data-mood="great"]')).not.toBeNull();
  });
});

describe('LibraryScreen <48rem deferred load focus handoff', () => {
  it('does not yank focus back to Back if focus moved into the detail pane during load', async () => {
    stubViewportWidth(700);
    const made = setup();
    await made.workspace.load();

    let resolveDetail!: (value: LibraryItemDetailView) => void;
    const detailPromise = new Promise<LibraryItemDetailView>((resolve) => {
      resolveDetail = resolve;
    });
    const api = makeDeferredLibraryApi(detailPromise);

    render(LibraryScreen, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      loadApi: () => Promise.resolve(api),
      onOpenBacklink: vi.fn(),
    });

    const row = await screen.findByTestId('library-item-row');
    await fireEvent.click(row);

    const detailPanel = screen.getByTestId('library-detail-panel');
    const detailPane = detailPanel.parentElement;
    if (!detailPane) throw new Error('missing library detail pane');
    await waitFor(() => {
      expect(document.activeElement).toBe(detailPane);
    });

    // Simulate the user moving focus into an inner control inside the detail pane before detail finishes loading.
    detailPanel.setAttribute('tabindex', '0');
    detailPanel.focus();
    expect(document.activeElement).toBe(detailPanel);

    resolveDetail({
      item: SAMPLE_PAPER,
      backlinks: [],
    });

    const backBtn = await screen.findByTestId('library-detail-back');
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(document.activeElement).toBe(detailPanel);
    expect(document.activeElement).not.toBe(backBtn);
  });
});

describe('TodayHubPage tri-state routines rail', () => {
  it('reserves rail while routines load and collapses cleanly when confirmed empty', async () => {
    const made = setup();
    await made.workspace.load();
    vi.spyOn(made.backend, 'accountToday').mockResolvedValue(
      makeAgendaToday(made.world.workspace.id),
    );
    let resolveRoutines!: (value: TodayRoutines) => void;
    const routinesPromise = new Promise<TodayRoutines>((resolve) => {
      resolveRoutines = resolve;
    });
    vi.spyOn(made.backend, 'routines').mockResolvedValue({
      today: vi.fn().mockReturnValue(routinesPromise),
    } as unknown as Awaited<ReturnType<NonNullable<typeof made.backend.routines>>>);

    history.replaceState(null, '', '/today');
    const router = new Router('');
    render(TodayHubPage, { workspace: made.workspace, router });

    const hub = await screen.findByTestId('today-hub-page');
    await waitFor(() => {
      expect(screen.queryByTestId('today-hub-skeleton')).toBeNull();
    });
    const columns = hub.querySelector('.today-columns');
    const aside = within(hub).getByTestId('today-aside');
    expect(columns).toHaveAttribute('data-has-aside', 'true');
    expect(aside).toHaveAttribute('data-loading-only', 'true');
    expect(within(aside).getByTestId('today-routines-skeleton')).toBeInTheDocument();

    resolveRoutines({ today: '2026-05-10', routines: [] });
    await waitFor(() => {
      expect(screen.queryByTestId('today-routines-skeleton')).toBeNull();
      expect(aside).toHaveAttribute('hidden');
      expect(columns).toHaveAttribute('data-has-aside', 'false');
    });
  });

  it('replaces the routines skeleton in place without toggling the rail when routines arrive', async () => {
    const made = setup();
    await made.workspace.load();
    vi.spyOn(made.backend, 'accountToday').mockResolvedValue(
      makeAgendaToday(made.world.workspace.id),
    );
    let resolveRoutines!: (value: TodayRoutines) => void;
    const routinesPromise = new Promise<TodayRoutines>((resolve) => {
      resolveRoutines = resolve;
    });
    vi.spyOn(made.backend, 'routines').mockResolvedValue({
      today: vi.fn().mockReturnValue(routinesPromise),
    } as unknown as Awaited<ReturnType<NonNullable<typeof made.backend.routines>>>);

    history.replaceState(null, '', '/today');
    const router = new Router('');
    render(TodayHubPage, { workspace: made.workspace, router });

    const hub = await screen.findByTestId('today-hub-page');
    await waitFor(() => {
      expect(screen.queryByTestId('today-hub-skeleton')).toBeNull();
    });
    const columns = hub.querySelector('.today-columns');
    const aside = within(hub).getByTestId('today-aside');
    expect(columns).toHaveAttribute('data-has-aside', 'true');

    resolveRoutines({
      today: '2026-05-10',
      routines: [
        {
          id: 'r1',
          title: 'Morning Walk',
          icon: '🚶',
          color: 'green',
          kind: 'check',
          targetValue: 1,
          unit: '',
          targetDaysPerWeek: 5,
          todayValue: 0,
          thisWeekDone: 2,
          currentWeeklyStreak: 1,
        },
      ],
    });

    await waitFor(() => {
      expect(screen.queryByTestId('today-routines-skeleton')).toBeNull();
      expect(within(aside).getByTestId('today-routines')).toBeInTheDocument();
    });
    expect(aside).not.toHaveAttribute('hidden');
    expect(aside).not.toHaveAttribute('data-loading-only');
    expect(columns).toHaveAttribute('data-has-aside', 'true');
  });
});
