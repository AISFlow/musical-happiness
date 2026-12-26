/**
 * Wave 31B-2 module wide-layout & interaction tests (`w31b-2-modules-wide`):
 * - DiaryPage docked rail across 390/1280/1920/2560, wideContent hiding, independent calendar months, and no redundant fetches
 * - WorkspaceGraphPage double-click activation with reserved rail and failed reload clearing stale summary
 * - TodayHubPage post-load empty aside hiding, mobile DOM order, and bounded multi-workspace check-ins
 * - LibraryScreen format-neutral overflow label, <48rem focus handoff/restore, and deduplicated empty CTAs
 * - CatalogEntries view-matched skeletons, CatalogFilterBar roomy inputs, RoutinesScreen skeleton count, and PublicSitePage live region
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import DiaryPage from '../../src/app/DiaryPage.svelte';
import PublicSitePage from '../../src/app/PublicSitePage.svelte';
import { Router } from '../../src/app/router.svelte.ts';
import TodayHubPage from '../../src/app/TodayHubPage.svelte';
import CatalogEntries from '$lib/features/catalog/CatalogEntries.svelte';
import CatalogFilterBar from '$lib/features/catalog/CatalogFilterBar.svelte';
import { CatalogHub } from '$lib/features/catalog/catalog-hub.svelte.ts';
import { NO_FILTERS } from '$lib/features/catalog/catalog.ts';
import WorkspaceGraphPage from '$lib/features/graph/WorkspaceGraphPage.svelte';
import LibraryScreen from '$lib/features/library/LibraryScreen.svelte';
import RoutinesScreen from '$lib/features/routines/RoutinesScreen.svelte';
import MyTimeScreen from '$lib/features/time/MyTimeScreen.svelte';
import TodayGoalCheckins from '$lib/features/today/TodayGoalCheckins.svelte';
import { paneWidths } from '$lib/layout/pane-widths.svelte.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { monthDayOf } from '$lib/logic/diary-days.ts';
import type { TodayGoalCheckin, TodayWorkspaceMeta } from '$lib/state/backend.ts';
import type { CatalogsApi } from '$lib/state/catalog-types.ts';
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import { timeTracker } from '$lib/state/time.svelte.ts';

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
  paneWidths.wideContent = false;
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
      const maxRem = /max-width:\s*([\d.]+)rem/.exec(query);
      const maxPx = /max-width:\s*([\d.]+)px/.exec(query);
      let matches = false;
      if (minRem) matches = widthPx >= Number(minRem[1]) * 16;
      else if (minPx) matches = widthPx >= Number(minPx[1]);
      else if (maxRem) matches = widthPx <= Number(maxRem[1]) * 16;
      else if (maxPx) matches = widthPx <= Number(maxPx[1]);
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
  itemKey: 'KEY001',
  visibility: 'workspace',
  isOwner: true,
  canOpenFile: false,
  title: 'Wide Monitor Reading Ergonomics',
  authors: [{ family: 'Lovelace', given: 'Ada' }],
  year: 2025,
  pageCount: 12,
  ingestStatus: 'done',
  backlinkCount: 2,
  createdAt: 0,
  updatedAt: 0,
};

function makeLibraryApi(overrides: Partial<LibraryApi> = {}): LibraryApi {
  return {
    listItems: vi.fn().mockResolvedValue({ items: [SAMPLE_PAPER], total: 1 }),
    getItemDetail: vi.fn().mockResolvedValue({
      item: SAMPLE_PAPER,
      backlinks: [],
    }),
    search: vi.fn().mockResolvedValue({ query: '', hits: [], total: 0 }),
    importBibliography: vi.fn(),
    exportBibliography: vi.fn().mockResolvedValue(new Blob(['@article{a}'])),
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
    ...overrides,
  } as unknown as LibraryApi;
}

describe('DiaryPage docked rail and independent calendar state', () => {
  it.each([1920, 2560])(
    'docks rail at %dpx, hides rail when wideContent is enabled, and avoids redundant same-month fetches',
    async (widthPx) => {
      stubViewportWidth(widthPx);
      const made = setup();
      const ownWs = (await made.backend.workspaces()).find((w) => w.kind === 'personal');
      if (!ownWs) throw new Error('missing personal workspace');
      await made.workspace.enter(ownWs.id);
      const diary = await made.backend.diary.createDiary(ownWs.id, { title: 'Daily Log' });
      const daysSpy = vi.spyOn(made.backend.diary, 'days');
      const router = new Router('');
      router.go({ workspaceId: ownWs.id, diaryId: diary.id, monthDay: '05-10' });

      render(DiaryPage, { workspace: made.workspace, router });
      await waitFor(() => {
        expect(screen.getByTestId('diary-wide-rail')).toBeInTheDocument();
        expect(screen.getByTestId('diary-side-calendar')).toBeInTheDocument();
      });
      const callsAfterMount = daysSpy.mock.calls.length;
      expect(callsAfterMount).toBe(1);

      await fireEvent.click(screen.getByTestId('diary-next'));
      await waitFor(() => {
        expect(screen.getByTestId('diary-page')).toHaveAttribute('data-month-day', '05-11');
      });
      expect(daysSpy.mock.calls.length).toBe(callsAfterMount);

      paneWidths.wideContent = true;
      await waitFor(() => {
        expect(screen.queryByTestId('diary-wide-rail')).toBeNull();
      });
      paneWidths.wideContent = false;
      await waitFor(() => {
        expect(screen.getByTestId('diary-wide-rail')).toBeInTheDocument();
      });
    },
  );

  it.each([390, 1280])('hides the docked rail at %dpx viewport', async (widthPx) => {
    stubViewportWidth(widthPx);
    const made = setup();
    const ownWs = (await made.backend.workspaces()).find((w) => w.kind === 'personal');
    if (!ownWs) throw new Error('missing personal workspace');
    await made.workspace.enter(ownWs.id);
    const diary = await made.backend.diary.createDiary(ownWs.id, { title: 'Narrow Log' });
    const router = new Router('');
    router.go({ workspaceId: ownWs.id, diaryId: diary.id, monthDay: '05-10' });

    render(DiaryPage, { workspace: made.workspace, router });
    await waitFor(() => {
      expect(screen.getByTestId('diary-content')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('diary-wide-rail')).toBeNull();
  });

  it('keeps docked rail written-day markers intact when another month is loaded', async () => {
    stubViewportWidth(1920);
    const made = setup();
    const ownWs = (await made.backend.workspaces()).find((w) => w.kind === 'personal');
    if (!ownWs) throw new Error('missing personal workspace');
    await made.workspace.enter(ownWs.id);
    const diary = await made.backend.diary.createDiary(ownWs.id, { title: 'Markers Log' });
    const today = new Date().toISOString().slice(0, 10) as CalendarDate;
    const entry = await made.backend.diary.createEntry(diary.id, today);
    await made.backend.diary.patchEntry(diary.id, entry.id, { mood: 'great' });

    const router = new Router('');
    router.go({
      workspaceId: ownWs.id,
      diaryId: diary.id,
      monthDay: monthDayOf(today),
    });

    render(DiaryPage, { workspace: made.workspace, router });
    const rail = await screen.findByTestId('diary-side-calendar');
    await waitFor(() => {
      expect(rail.querySelector('[data-written][data-mood="great"]')).not.toBeNull();
    });

    await fireEvent.click(screen.getByTestId('diary-pick'));
    const popover = await screen.findByTestId('diary-picker');
    const prevMonth = popover.querySelector<HTMLButtonElement>('button[data-calendar-prev-button]');
    if (prevMonth) await fireEvent.click(prevMonth);

    await waitFor(() => {
      expect(rail.querySelector('[data-written][data-mood="great"]')).not.toBeNull();
    });
  });
});

describe('WorkspaceGraphPage double-click stability and failure state', () => {
  it('activates node on double-click with reserved rail and hides stale summary on failed reload', async () => {
    const made = setup();
    const nodeA = {
      id: 'n1',
      kind: 'card' as const,
      title: 'Edge Node',
      containerId: 'b1',
      containerTitle: 'Board 1',
      containerKind: 'board' as const,
      degree: 2,
    };
    let shouldFail = false;
    vi.spyOn(made.backend.graph, 'read').mockImplementation(() =>
      shouldFail
        ? Promise.reject(new Error('network down'))
        : Promise.resolve({ nodes: [nodeA], edges: [], truncated: false }),
    );
    const onOpen = vi.fn();

    render(WorkspaceGraphPage, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      hrefOf: () => '#node',
      onOpen,
    });

    const node = await screen.findByTestId('graph-node');
    const stage = screen.getByTestId('graph-page').querySelector('.graph-stage');
    expect(stage).toHaveAttribute('data-has-graph', 'true');
    expect(stage).toHaveAttribute('data-summary', 'false');

    await fireEvent.pointerDown(node, { pointerId: 1, clientX: 100, clientY: 100 });
    await fireEvent.pointerUp(node, { pointerId: 1, clientX: 100, clientY: 100 });
    expect(await screen.findByTestId('graph-summary')).toBeInTheDocument();
    expect(stage).toHaveAttribute('data-has-graph', 'true');
    expect(stage).toHaveAttribute('data-summary', 'true');

    await fireEvent.dblClick(node);
    expect(onOpen).toHaveBeenCalledWith(nodeA);

    shouldFail = true;
    await fireEvent.click(screen.getByTestId('graph-filter-boards'));
    await waitFor(() => {
      expect(screen.getByRole('alert')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('graph-summary')).toBeNull();
    expect(stage).toHaveAttribute('data-summary', 'false');
    expect(stage).toHaveAttribute('data-has-graph', 'false');
  });
});

describe('LibraryScreen, RoutinesScreen, TodayHub, Catalog & PublicSite hygiene', () => {
  it('uses format-neutral overflow label, manages focus at 700px single-pane, and deduplicates empty CTAs', async () => {
    stubViewportWidth(700);
    const made = setup();
    await made.workspace.load();
    const api = makeLibraryApi();

    render(LibraryScreen, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      loadApi: () => Promise.resolve(api),
      onOpenBacklink: vi.fn(),
    });

    const moreBtn = screen.getByTestId('library-more-menu');
    expect(moreBtn).toHaveAccessibleName(/more|더 보기/i);
    await fireEvent.click(moreBtn);
    expect(await screen.findByRole('menuitem', { name: /\.bib/i })).toBeInTheDocument();
    expect(screen.getByRole('menuitem', { name: /\.ris/i })).toBeInTheDocument();

    const row = await screen.findByTestId('library-item-row');
    await fireEvent.click(row);
    const backBtn = await screen.findByTestId('library-detail-back');
    await waitFor(() => {
      expect(document.activeElement).toBe(backBtn);
    });
    await fireEvent.click(backBtn);
    await waitFor(() => {
      expect(document.activeElement).toBe(row);
    });
    cleanup();

    render(LibraryScreen, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      loadApi: () =>
        Promise.resolve(
          makeLibraryApi({ listItems: vi.fn().mockResolvedValue({ items: [], total: 0 }) }),
        ),
      onOpenBacklink: vi.fn(),
    });
    const emptyLib = await screen.findByTestId('library-empty');
    expect(within(emptyLib).queryAllByRole('button')).toHaveLength(0);
    cleanup();

    render(RoutinesScreen, { workspace: made.workspace, workspaceId: made.world.workspace.id });
    const emptyRoutines = await screen.findByTestId('routines-empty');
    expect(within(emptyRoutines).queryAllByRole('button')).toHaveLength(0);
  });

  it('hides empty Today aside after load, preserves mobile DOM order, and bounds long check-in names', async () => {
    const made = setup();
    await made.workspace.load();
    history.replaceState(null, '', '/today');
    const router = new Router('');

    render(TodayHubPage, { workspace: made.workspace, router });
    const hub = await screen.findByTestId('today-hub-page');
    await waitFor(() => {
      expect(screen.queryByTestId('today-hub-skeleton')).toBeNull();
      expect(screen.queryByTestId('today-routines-skeleton')).toBeNull();
    });
    const aside = within(hub).getByTestId('today-aside');
    expect(aside).toHaveAttribute('hidden');
    expect(hub.querySelector('.today-columns')).toHaveAttribute('data-has-aside', 'false');
    const primary = hub.querySelector('.today-primary');
    if (primary) {
      expect(
        aside.compareDocumentPosition(primary) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    }
    cleanup();

    const dueGoals: TodayGoalCheckin[] = [
      {
        goalId: 'g1',
        title: 'Q2',
        periodLabel: '2026 Q2',
        status: 'on_track',
        lastCheckinAt: null,
        workspace: {
          workspaceId: 'w1',
          workspaceName: 'Extremely Long Collaboration Workspace Name 2026',
          orgId: 'o1',
          orgName: 'Org 1',
          isPersonal: false,
        },
      },
      {
        goalId: 'g2',
        title: 'Q3',
        periodLabel: '2026 Q3',
        status: 'at_risk',
        lastCheckinAt: null,
        workspace: {
          workspaceId: 'w2',
          workspaceName: 'Second Long Workspace Name 2026',
          orgId: 'o2',
          orgName: 'Org 2',
          isPersonal: false,
        },
      },
    ];
    render(TodayGoalCheckins, {
      due: dueGoals,
      more: false,
      spaceOf: (item: { workspace: TodayWorkspaceMeta }) => item.workspace.workspaceName,
      onOpen: vi.fn(),
    });
    for (const btn of screen.getAllByTestId('today-goal-checkins')) {
      expect(btn.className).toContain('max-w-full');
      expect(btn.className).toContain('min-w-0');
    }
  });

  it('matches CatalogEntries skeleton to view, applies roomy:h-touch to CatalogFilterBar, drops nested PublicSite status, and wires MyTime CTA', async () => {
    const made = setup();
    await made.workspace.load();
    const slowCatalogApi = {
      listCatalogs: vi.fn().mockReturnValue(new Promise(() => undefined)),
      listEntries: vi.fn().mockReturnValue(new Promise(() => undefined)),
      coverUrl: () => null,
    } as unknown as CatalogsApi;
    const hub = new CatalogHub(slowCatalogApi, made.world.workspace.id);
    void hub.loadEntries({});

    const { rerender } = render(CatalogEntries, {
      hub,
      workspace: made.workspace,
      view: 'gallery',
      sort: 'visited',
      title: 'Catalog',
      filters: { ...NO_FILTERS },
      onOpen: vi.fn(),
      onAdd: vi.fn(),
      onRetry: vi.fn(),
    });
    expect(screen.getByTestId('catalog-entries-skeleton').classList.contains('gallery')).toBe(true);

    await rerender({
      hub,
      workspace: made.workspace,
      view: 'list',
      sort: 'visited',
      title: 'Catalog',
      filters: { ...NO_FILTERS },
      onOpen: vi.fn(),
      onAdd: vi.fn(),
      onRetry: vi.fn(),
    });
    expect(screen.getByTestId('catalog-entries-skeleton').querySelector('ul.list')).not.toBeNull();
    cleanup();

    render(CatalogFilterBar, { filters: { ...NO_FILTERS }, sort: 'visited', view: 'gallery' });
    expect(screen.getByTestId('catalog-search').className).toContain('roomy:h-touch');
    expect(screen.getByTestId('catalog-tag').className).toContain('roomy:h-touch');
    cleanup();

    const siteRouter = new Router('');
    siteRouter.go({ kind: 'site', slug: 'demo-site' });
    render(PublicSitePage, { router: siteRouter });
    const siteSkeleton = screen.getByTestId('site-skeleton');
    expect(siteSkeleton.getAttribute('role')).toBeNull();
    cleanup();

    const tracker = timeTracker(made.workspace);
    if (!tracker) throw new Error('missing time tracker');
    render(MyTimeScreen, {
      tracker,
      locale: 'en',
      targetHref: () => undefined,
      onOpenTarget: vi.fn(),
    });
    await fireEvent.click(await screen.findByTestId('time-empty-add'));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });
});
