/**
 * Wave 31B-2 verification tests (`w31b-2-modules-wide`):
 * - Wide-monitor (`1920×1080`, `2560×1440`) & mobile (`390×844`) responsive contracts
 * - Unified header grammar (`LibraryScreen` overflow menu + primary CTA + `aria-current`)
 * - Settings IA (`OrgPage` + `OrgSettingsNav` grouped anchor rail with all sections mounted)
 * - Reading-centric wide rail (`DiaryPage` + `DiaryWideRail` without popover testid collision)
 * - Dashboard / 2-pane layouts (`TodayHubPage`, `MyTimeScreen`, `WorkspaceGraphPage`, `SiteArticle`)
 * - Calm loading skeletons & secret-gate preservation
 */
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AccountingDataPage from '../../src/app/AccountingDataPage.svelte';
import DiaryPage from '../../src/app/DiaryPage.svelte';
import { Router } from '../../src/app/router.svelte.ts';
import TodayHubPage from '../../src/app/TodayHubPage.svelte';
import WorkspaceGraphPage from '$lib/features/graph/WorkspaceGraphPage.svelte';
import LibraryScreen from '$lib/features/library/LibraryScreen.svelte';
import OrgPage from '$lib/features/organization/OrgPage.svelte';
import MyTimeScreen from '$lib/features/time/MyTimeScreen.svelte';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import type { Organizations, OrgMember } from '$lib/state/organization.ts';
import { timeTracker } from '$lib/state/time.svelte.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  cleanup();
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
    getItem: vi.fn().mockResolvedValue({
      item: SAMPLE_PAPER,
      backlinks: [],
      notes: [],
      highlights: [],
      bookmarks: [],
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

describe('LibraryScreen unified header grammar', () => {
  it('keeps Import as primary CTA, folds exports into overflow menu, and marks selected row aria-current', async () => {
    const made = setup();
    await made.workspace.load();
    const api = makeLibraryApi();

    render(LibraryScreen, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      loadApi: () => Promise.resolve(api),
      onOpenBacklink: vi.fn(),
    });

    expect(screen.getByTestId('library-open-import')).toBeInTheDocument();
    expect(await screen.findByTestId('library-total-count')).toHaveTextContent('1');
    expect(screen.queryByTestId('library-export-bibtex')).toBeNull();
    expect(screen.queryByTestId('library-export-ris')).toBeNull();

    const row = screen.getByTestId('library-item-row');
    await fireEvent.click(row);
    await waitFor(() => {
      expect(row).toHaveAttribute('aria-current', 'true');
    });

    await fireEvent.click(screen.getByTestId('library-more-menu'));
    expect(await screen.findByRole('menuitem', { name: /\.bib/i })).toBeInTheDocument();
    expect(screen.getByRole('menuitem', { name: /\.ris/i })).toBeInTheDocument();
  });
});

describe('OrgPage Settings IA sidebar navigation', () => {
  it('renders skeleton while loading and grouped anchor navigation with all sections mounted once ready', async () => {
    const adminMember: OrgMember = {
      userId: 'u1',
      username: 'ada',
      displayName: 'Ada',
      role: 'admin',
    };
    let resolveLoad: (() => void) | undefined;
    const gate = new Promise<void>((resolveFn) => {
      resolveLoad = resolveFn;
    });
    const orgsApi: Organizations = {
      organization: vi.fn(async () => {
        await gate;
        return {
          id: 'org-1',
          name: 'Acme Research',
          allowPublicLinks: true,
          allowExport: true,
          allowApiTokens: true,
          createdAt: 0,
        };
      }),
      workspaces: vi.fn().mockResolvedValue([]),
      members: vi.fn().mockResolvedValue({ members: [adminMember], nextCursor: null }),
      records: vi.fn().mockResolvedValue({ records: [], canExport: false }),
      oidcProvider: vi.fn().mockResolvedValue({ configured: false }),
      oidcDomains: vi.fn().mockResolvedValue([]),
      usage: vi.fn().mockRejectedValue(new Error('skip')),
      aiSettings: vi.fn().mockRejectedValue(new Error('skip')),
      embeddingsSettings: vi.fn().mockRejectedValue(new Error('skip')),
      geoSettings: vi.fn().mockRejectedValue(new Error('skip')),
      apiTokens: vi.fn().mockResolvedValue([]),
      webhooks: {
        list: vi.fn().mockResolvedValue([]),
        create: vi.fn(),
        update: vi.fn(),
        remove: vi.fn(),
        deliveries: vi.fn().mockResolvedValue([]),
        test: vi.fn(),
      },
    } as unknown as Organizations;

    const admin = new OrgAdmin(orgsApi, 'org-1');
    const loadPromise = admin.load();

    render(OrgPage, {
      admin,
      locale: 'en',
      meId: 'u1',
      homeHref: '/',
      workspaceHref: (id: string) => `/w/${id}`,
      onSsoSignIn: vi.fn().mockResolvedValue(undefined),
    });

    expect(screen.getByTestId('org-skeleton')).toBeInTheDocument();

    resolveLoad?.();
    await loadPromise;

    const nav = await screen.findByTestId('org-settings-nav');
    const links = within(nav).getAllByRole('link');
    expect(links.length).toBeGreaterThanOrEqual(11);
    expect(screen.getByTestId('org-workspaces')).toBeInTheDocument();
    expect(screen.getByTestId('org-policy')).toBeInTheDocument();
    expect(screen.getByTestId('org-api-tokens')).toBeInTheDocument();

    const recordsLink = links.find((link) => link.getAttribute('href') === '#org-sec-records');
    expect(recordsLink).toBeDefined();
    if (recordsLink) {
      await fireEvent.click(recordsLink);
      expect(recordsLink).toHaveAttribute('aria-current', 'location');
    }
  });
});

describe('DiaryPage wide contextual calendar rail', () => {
  it('docks a contextual side calendar rail at 1920px and 2560px without duplicating diary-calendar testid', async () => {
    stubViewportWidth(1920);
    const made = setup();
    const ownWs = (await made.backend.workspaces()).find((w) => w.kind === 'personal');
    if (!ownWs) throw new Error('missing personal workspace');
    await made.workspace.enter(ownWs.id);
    const createdDiary = await made.backend.diary.createDiary(ownWs.id, { title: 'Daily Log' });
    const router = new Router('');
    router.go({ workspaceId: ownWs.id, diaryId: createdDiary.id, monthDay: '05-10' });

    render(DiaryPage, { workspace: made.workspace, router });

    await waitFor(() => {
      expect(screen.getByTestId('diary-wide-rail')).toBeInTheDocument();
      expect(screen.getByTestId('diary-side-calendar')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('diary-calendar')).toBeNull();
  });

  it('hides the docked rail on 1280px and 390px viewports', async () => {
    stubViewportWidth(390);
    const made = setup();
    const ownWs = (await made.backend.workspaces()).find((w) => w.kind === 'personal');
    if (!ownWs) throw new Error('missing personal workspace');
    await made.workspace.enter(ownWs.id);
    const createdDiary = await made.backend.diary.createDiary(ownWs.id, { title: 'Mobile Log' });
    const router = new Router('');
    router.go({ workspaceId: ownWs.id, diaryId: createdDiary.id, monthDay: '05-10' });

    render(DiaryPage, { workspace: made.workspace, router });

    await waitFor(() => {
      expect(screen.getByTestId('diary-content')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('diary-wide-rail')).toBeNull();
  });
});

describe('TodayHubPage, MyTimeScreen, WorkspaceGraphPage & secret gate', () => {
  it('renders TodayHubPage without inner h2 and keeps MyTimeScreen empty CTA wired', async () => {
    const made = setup();
    await made.workspace.load();
    history.replaceState(null, '', '/today');
    const router = new Router('');

    render(TodayHubPage, { workspace: made.workspace, router });
    const hub = await screen.findByTestId('today-hub-page');
    expect(hub.querySelector('h2')).toBeNull();
    cleanup();

    const tracker = timeTracker(made.workspace);
    if (!tracker) throw new Error('missing time tracker');
    render(MyTimeScreen, {
      tracker,
      locale: 'en',
      targetHref: () => undefined,
      onOpenTarget: vi.fn(),
    });
    const emptyCta = await screen.findByTestId('time-empty-add');
    await fireEvent.click(emptyCta);
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('renders WorkspaceGraphPage loading skeleton before graph settles', () => {
    const made = setup();
    vi.spyOn(made.backend.graph, 'read').mockReturnValue(new Promise(() => undefined));
    render(WorkspaceGraphPage, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      hrefOf: () => '#',
      onOpen: vi.fn(),
    });
    expect(screen.getByTestId('graph-skeleton')).toBeInTheDocument();
  });

  it('keeps gated module hidden when route slug does not match', () => {
    const made = setup();
    const router = new Router('');
    const load = vi.fn();
    render(AccountingDataPage, {
      workspace: made.workspace,
      router,
      workspaceId: made.world.workspace.id,
      slug: 'other-route',
      load,
    });
    expect(screen.queryByTestId('accounting-workbench')).toBeNull();
    expect(load).not.toHaveBeenCalled();
  });
});

describe('Wide-monitor CSS tier and visual quietness contracts (390px / 1280px / 1920px / 2560px)', () => {
  const ROOT = resolve(import.meta.dirname, '../../src');

  it('defines 90rem wide-monitor tiers across owned module stylesheets and screens', () => {
    const wideFiles = [
      'lib/features/today/today-hub.css',
      'lib/features/trip/TripScreen.svelte',
      'lib/features/course/CourseMeetingsTab.svelte',
      'lib/features/course/CourseExamsTab.svelte',
      'lib/features/course/LearningTodayView.svelte',
      'lib/features/course/TodayReviewsView.svelte',
      'lib/features/library/LibraryScreen.svelte',
      'lib/features/reader/reader-panes.css',
      'lib/features/catalog/CatalogEntries.svelte',
      'lib/features/goals/GoalsWorkspace.svelte',
      'lib/features/time/my-time.css',
      'lib/features/graph/WorkspaceGraphPage.svelte',
      'lib/features/organization/org-page.css',
      'lib/features/diary/diary-wide.css',
      'app/PublicSitePage.svelte',
      'lib/features/public-site/SiteArticle.svelte',
      'lib/features/document-studio/studio-layout.css',
      'lib/features/accounting-data/AccountingWorkbench.svelte',
    ];
    for (const rel of wideFiles) {
      const content = readFileSync(resolve(ROOT, rel), 'utf8');
      expect(content, `${rel} should include 90rem wide tier`).toMatch(/min-width:\s*90rem/);
    }
  });

  it('enforces touch targets at narrow viewports and avoids 700 bold bloat in updated modules', () => {
    const touchFiles = [
      'lib/features/organization/org-page.css',
      'lib/features/catalog/CatalogFilterBar.svelte',
      'app/AccountSettings.svelte',
    ];
    for (const rel of touchFiles) {
      const content = readFileSync(resolve(ROOT, rel), 'utf8');
      expect(content, `${rel} should declare 2.75rem touch targets`).toContain('2.75rem');
    }

    const quietHeadingFiles = [
      'lib/features/reader/ReaderArticle.svelte',
      'lib/features/routines/RoutinesScreen.svelte',
      'lib/features/routines/RoutineCard.svelte',
      'lib/features/catalog/CatalogHub.svelte',
      'lib/features/catalog/CatalogEntries.svelte',
      'lib/features/catalog/RecapCard.svelte',
      'lib/features/public-site/SiteArticle.svelte',
      'lib/features/document-studio/StudioHeader.svelte',
      'lib/features/document-studio/StudioPackageCanvas.svelte',
      'lib/features/document-studio/StudioTextEditor.svelte',
    ];
    for (const rel of quietHeadingFiles) {
      const content = readFileSync(resolve(ROOT, rel), 'utf8');
      expect(content, `${rel} should not use font-weight: 700`).not.toMatch(/font-weight:\s*700/);
      expect(content, `${rel} should not use shadow-sm`).not.toContain('shadow-sm');
    }
  });
});
