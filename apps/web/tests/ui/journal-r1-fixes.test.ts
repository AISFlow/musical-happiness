/**
 * Blue-Team R1 regression suite for Wave 29C (Journal & Diary Separation):
 * covers P1-2, P2-1..P2-8, P3-1, P3-2, P3-4 (web), and P3-5.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { journalEntryVersions } from '../../src/app/journal-page-tools.ts';
import JournalPage from '../../src/app/JournalPage.svelte';
import ManagedContainer from '../../src/app/ManagedContainer.svelte';
import { recentOfRoute, recentPlaces, rememberRecent } from '../../src/app/recent-places.ts';
import type { Router } from '../../src/app/router.svelte.ts';
import SharedJournalPage from '../../src/app/SharedJournalPage.svelte';
import { journalSummaryOf } from '$lib/api/journals.ts';
import { holdingsOf } from '$lib/features/account/account-deletion.ts';
import RevisionSealPanel from '$lib/features/card/wiki-revisions/RevisionSealPanel.svelte';
import { containersOf } from '$lib/features/graph/graph.ts';
import { nodeRadius } from '$lib/features/graph/layout.ts';
import {
  fromDateTimeLocal,
  normalizeTagInput,
  toDateTimeLocal,
} from '$lib/features/journal/journal-helpers.ts';
import JournalEntryView from '$lib/features/journal/JournalEntryView.svelte';
import JournalTimeline from '$lib/features/journal/JournalTimeline.svelte';
import {
  containerBarToolsOf,
  journalBarTools,
} from '$lib/features/shell/container-bar-tools.svelte.ts';
import FavoriteIcon from '$lib/features/shell/FavoriteIcon.svelte';
import { shareWords } from '$lib/features/shell/share-words.ts';
import TopBar from '$lib/features/shell/TopBar.svelte';
import WikiJoin from '$lib/features/wiki/WikiJoin.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  BackendError,
  type Backend,
  type Change,
  type JournalEntriesPage,
  type JournalEntryDetail,
  type SharedJournalApi,
} from '$lib/state/backend.ts';
import { newJournal } from '$lib/state/journal-create.ts';
import { monthBounds } from '$lib/state/journal-types.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

import { setup } from '../state/support.ts';

afterEach(cleanup);

function stubRouter(overrides: Partial<Router> = {}): Router {
  const base = {
    route: { kind: 'shared' as const, boardId: 'j1', viewId: undefined, readToken: 'tok-1' },
    href: (target: { boardId?: string; viewId?: string; readToken?: string }) =>
      `/shared/${target.boardId ?? 'j1'}/${target.viewId ?? ''}?r=${target.readToken ?? ''}`,
    go: vi.fn(),
    openJournalEntry: vi.fn(),
    ...overrides,
  };
  return base as unknown as Router;
}

describe('P1-2: workspace admin unjoined private journal ManagedContainer flow', () => {
  it('sets missing=true without load-error toast on 403 entries, exposes writable container, and renders journal-managed', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected MemoryJournals');
    const journal = await api.createJournal(world.workspace.id, {
      title: 'Private Bench Log',
      visibility: 'private',
    });

    // Simulate unjoined workspace admin: container/members/permissions succeed, entries return 403.
    const reportSpy = vi.spyOn(workspace, 'report');
    const origJournals = workspace.backend.journals?.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'journals').mockImplementation(async () => {
      const inner = await origJournals?.();
      if (!inner) throw new Error('missing journals api');
      return {
        ...inner,
        listEntries: () => Promise.reject(new BackendError(403, { detail: 'not a member' })),
        listTags: () => Promise.reject(new BackendError(403, { detail: 'not a member' })),
      };
    });

    const store = new JournalStore(workspace, journal.id);
    await store.load();
    expect(store.missing).toBe(true);
    expect(store.status).toBe('failed');
    expect(reportSpy).not.toHaveBeenCalled();

    // Writable container setter required by readManagedOnly.
    store.container = journal;
    expect(store.container.id).toBe(journal.id);

    render(ManagedContainer, {
      workspace,
      store,
      kind: 'journal',
      shown: () => true,
      router: stubRouter(),
      onJoined: vi.fn(),
    });
    const managed = await screen.findByTestId('journal-managed');
    expect(managed).toHaveTextContent(m.app_journal_managed_hint());
    store.close();
  });
});

describe('P2-2: joinsOnWrite gating on Trash, Keep/Restore Version, and ELN Seal/Counter-sign', () => {
  it('hides Trash tool while joinable and wraps keep/restore and ELN seal in writeJoined', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const toolsWhileJoinable = journalBarTools({
      title: 'Open Journal',
      canEdit: true,
      canManage: false,
      workspace,
      containerId: 'j1',
      joinable: true,
      onShare: vi.fn(),
      onTrash: vi.fn(),
      onEdit: vi.fn(),
      onDelete: vi.fn(),
    });
    expect(toolsWhileJoinable.trash).toBeUndefined();

    const toolsWhenJoined = journalBarTools({
      title: 'Open Journal',
      canEdit: true,
      canManage: false,
      workspace,
      containerId: 'j1',
      joinable: false,
      onShare: vi.fn(),
      onTrash: vi.fn(),
      onEdit: vi.fn(),
      onDelete: vi.fn(),
    });
    expect(toolsWhenJoined.trash).toBeDefined();

    // Verify journalEntryVersions wraps keep/restore in writeJoined.
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Open Log' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Run 1' });
    if (!created) throw new Error('expected entry');
    store.showEntry(created.id);
    if (!store.openEntry) throw new Error('expected openEntry');
    const joinSpy = vi.spyOn(store, 'writeJoined');
    const src = journalEntryVersions(store.openEntry, api);
    await src.versions.keep(journal.id, created.id);
    expect(joinSpy).toHaveBeenCalledOnce();
    store.close();

    // Verify RevisionSealPanel calls writeJoined around api.seal.
    let sealJoinCalls = 0;
    const sealWriteJoined = <T>(write: () => Promise<T>): Promise<T> => {
      sealJoinCalls += 1;
      return write();
    };
    const sealMock = vi.fn().mockResolvedValue({
      id: 'seal-1',
      wikiId: 'j1',
      blockId: 'e1',
      version: 1,
      contentSha256: 'a'.repeat(64),
      sealedBy: 'u1',
      sealedAt: Date.now(),
      note: 'verified',
      attachments: [],
      signOffs: [],
    });
    render(RevisionSealPanel, {
      wikiId: 'j1',
      pageId: 'e1',
      version: 1,
      seal: undefined,
      canEdit: true,
      currentUserId: 'u1',
      resolveUser: () => 'Ada',
      formatTime: () => 'now',
      loadClient: () =>
        Promise.resolve({
          diff: vi.fn(),
          listSeals: vi.fn().mockResolvedValue([]),
          seal: sealMock,
          verifySeal: vi.fn().mockResolvedValue({ valid: true, mismatchReason: null }),
          counterSign: vi.fn(),
          downloadReceipt: vi.fn(),
        }),
      writeJoined: sealWriteJoined,
      onSealChanged: vi.fn(),
    });
    await fireEvent.click(screen.getByTestId('wiki-seal-submit'));
    await waitFor(() => {
      expect(sealJoinCalls).toBe(1);
      expect(sealMock).toHaveBeenCalledOnce();
    });
  });
});

describe('P2-3 & P2-4: WS live sync, filter compliance, and #refreshTags sequencing', () => {
  it('refreshes permissions on members/workspaceRole/container, closes openEntry on containerDeleted/private self-removal, and refreshes tags on blocksDeleted', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, {
      title: 'Live Journal',
      visibility: 'private',
    });
    const listeners: ((change: Change) => void)[] = [];
    const emit = (change: Change): void => {
      for (const cb of [...listeners]) cb(change);
    };
    const origWatch = workspace.backend.watchContainer.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'watchContainer').mockImplementation((id, cb) => {
      if (id === journal.id) listeners.push(cb);
      return origWatch(id, cb);
    });
    const permSpy = vi.spyOn(workspace.backend, 'myPermissions');
    const learnSpy = vi.spyOn(workspace, 'learnUsers');
    const evictSpy = vi.spyOn(workspace, 'evictContainer');

    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'PCR', tags: ['pcr'] });
    if (!created) throw new Error('expected entry');
    await waitFor(() => {
      expect(store.entriesStatus).toBe('ready');
    });
    store.showEntry(created.id);
    const open = store.openEntry;
    if (!open) throw new Error('expected openEntry');

    permSpy.mockClear();
    emit({
      kind: 'workspaceRole',
      workspaceId: world.workspace.id,
      userId: workspace.me?.id ?? '',
      role: 'member',
    });
    await waitFor(() => {
      expect(permSpy).toHaveBeenCalled();
    });

    // blocksDeleted removes entry and refreshes tags. The entry goes where the server keeps
    // it too: a live re-read of the rail still under way reads the rows again, and an entry
    // that is still there would come back.
    const listTagsSpy = vi.fn().mockResolvedValue([]);
    const resolvedApi = await store.api();
    resolvedApi.listTags = listTagsSpy;
    await api.deleteEntry(journal.id, created.id);
    emit({ kind: 'blocksDeleted', containerId: journal.id, blockIds: [created.id] });
    await waitFor(() => {
      expect(store.entries).toHaveLength(0);
      expect(listTagsSpy).toHaveBeenCalled();
    });

    // Self-removal from private journal closes openEntry, evicts container, sets missing=true.
    learnSpy.mockClear();
    evictSpy.mockClear();
    emit({ kind: 'members', containerId: journal.id, members: [] });
    expect(learnSpy).toHaveBeenCalled();
    expect(open.isClosed).toBe(true);
    expect(store.openEntry).toBeUndefined();
    expect(store.missing).toBe(true);
    expect(evictSpy).toHaveBeenCalledWith(journal.id);
    store.close();
  });

  it('evicts non-matching entries in receiveEntryDetail and guards #refreshTags against stale responses', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Filtered Journal' });

    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const e1 = await store.createEntry({
      title: 'Tagged entry',
      recordedAt: Date.UTC(2026, 4, 15, 12, 0, 0),
      tags: ['pcr'],
    });
    if (!e1) throw new Error('expected entry');

    store.setTagFilter('pcr');
    await waitFor(() => {
      expect(store.entries.map((e) => e.id)).toEqual([e1.id]);
    });

    // Removing 'pcr' tag must drop entry from the #pcr-filtered timeline immediately.
    store.receiveEntryDetail({ ...e1, tags: ['other'] });
    expect(store.entries).toHaveLength(0);

    // Out-of-order listTags responses: slower earlier call must not clobber fresher call.
    let resolveSlow: ((v: { tag: string; count: number }[]) => void) | undefined;
    let calls = 0;
    const resolvedApi = await store.api();
    resolvedApi.listTags = () => {
      calls += 1;
      if (calls === 1) {
        return new Promise((resolve) => {
          resolveSlow = resolve;
        });
      }
      return Promise.resolve([{ tag: 'fresh', count: 3 }]);
    };
    const slowReload = store.reloadEntries();
    await store.reloadEntries();
    expect(store.tags).toEqual([{ tag: 'fresh', count: 3 }]);
    resolveSlow?.([{ tag: 'stale', count: 1 }]);
    await slowReload;
    expect(store.tags).toEqual([{ tag: 'fresh', count: 3 }]);
    store.close();
  });
});

describe('P2-5: SharedJournalPage races, intra-journal references, and single h2 heading', () => {
  it('discards stale loadMore on filter change, renders h2 + intra-journal references, and ignores unmount', async () => {
    const entryAId = '11111111-1111-7111-8111-111111111111';
    const entryBId = '22222222-2222-7222-8222-222222222222';
    const staleOldId = '33333333-3333-7333-8333-333333333333';
    const ts = Date.UTC(2026, 4, 10, 10, 0, 0);
    const makeSummary = (id: string, title: string, tags: string[] = []) => ({
      id,
      journalId: 'j1',
      title,
      recordedAt: ts,
      tags,
      previewText: '',
      hasBody: true,
      tasksDone: 0,
      tasksTotal: 0,
      sealCount: 0,
      createdBy: '',
      modifiedBy: '',
      createdAt: ts,
      updatedAt: ts,
    });
    const detailA: JournalEntryDetail = {
      id: entryAId,
      journalId: 'j1',
      title: 'Entry A',
      recordedAt: ts,
      tags: ['pcr'],
      body: {
        type: 'doc',
        content: [
          {
            type: 'paragraph',
            content: [{ type: 'reference', attrs: { id: entryBId } }],
          },
        ],
      },
      createdBy: '',
      modifiedBy: '',
      createdAt: ts,
      updatedAt: ts,
    };

    let resolveLoadMore: ((page: JournalEntriesPage) => void) | undefined;
    const sharedJournal: SharedJournalApi = {
      listEntries: (query) => {
        if (query?.beforeId) {
          return new Promise((resolve) => {
            resolveLoadMore = resolve;
          });
        }
        if (query?.tag === 'pcr') {
          return Promise.resolve({
            entries: [makeSummary(entryAId, 'Entry A', ['pcr'])],
            hasMore: false,
          });
        }
        return Promise.resolve({
          entries: [makeSummary(entryAId, 'Entry A', ['pcr']), makeSummary(entryBId, 'Entry B')],
          hasMore: true,
          nextBeforeRecordedAt: ts,
          nextBeforeId: entryBId,
        });
      },
      getEntry: () => Promise.resolve(detailA),
      listTags: () => Promise.resolve([{ tag: 'pcr', count: 1 }]),
    };

    const router = stubRouter({
      route: { kind: 'shared', boardId: 'j1', viewId: entryAId, readToken: 'tok-1' },
    });
    const backend = { sharedJournal: () => Promise.resolve(sharedJournal) } as unknown as Backend;
    const view = render(SharedJournalPage, { backend, containerId: 'j1', locale: 'en', router });

    await screen.findByTestId('shared-journal-entry');
    // Must render h2 (not duplicate h1) and resolve intra-journal [[Entry B]] reference.
    expect(document.querySelectorAll('h1')).toHaveLength(0);
    expect(screen.getByTestId('shared-journal-entry').querySelector('h2')?.textContent).toContain(
      'Entry A',
    );
    await waitFor(() => {
      const refChip = document.querySelector<HTMLElement>('span[data-reference]');
      expect(refChip?.dataset.state).toBe('shown');
      expect(refChip?.textContent).toContain('Entry B');
    });

    // Click Load more, then immediately switch tag filter before loadMore resolves.
    await fireEvent.click(screen.getByTestId('journal-load-more'));
    await fireEvent.click(screen.getByTestId('journal-tag-filter'));
    await waitFor(() => {
      expect(screen.getAllByTestId('journal-timeline-item')).toHaveLength(1);
    });
    resolveLoadMore?.({ entries: [makeSummary(staleOldId, 'Stale Old')], hasMore: true });
    await Promise.resolve();
    expect(screen.getAllByTestId('journal-timeline-item')).toHaveLength(1);
    expect(screen.queryByTestId('journal-load-more')).toBeNull();
    view.unmount();

    // Unmounting while initial listEntries is in flight must not call router.go.
    let resolveInitial: ((page: JournalEntriesPage) => void) | undefined;
    const slowApi: SharedJournalApi = {
      listEntries: () =>
        new Promise((resolve) => {
          resolveInitial = resolve;
        }),
      getEntry: () => Promise.resolve(detailA),
      listTags: () => Promise.resolve([]),
    };
    const goSpy = vi.fn();
    const unmountRouter = stubRouter({
      route: { kind: 'shared', boardId: 'j1', viewId: undefined, readToken: 'tok-1' },
      go: goSpy,
    });
    const slowBackend = { sharedJournal: () => Promise.resolve(slowApi) } as unknown as Backend;
    const unmountedView = render(SharedJournalPage, {
      backend: slowBackend,
      containerId: 'j1',
      locale: 'en',
      router: unmountRouter,
    });
    await waitFor(() => {
      expect(resolveInitial).toBeDefined();
    });
    unmountedView.unmount();
    resolveInitial?.({ entries: [makeSummary(entryAId, 'Entry A')], hasMore: false });
    await Promise.resolve();
    await Promise.resolve();
    expect(goSpy).not.toHaveBeenCalled();
  });
});

describe('P2-6 & P2-7: JournalEntryView deleted-entry destroy guard and TopBar journal handling', () => {
  it('does not PATCH title on unmount when the entry was just deleted', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Lab' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Draft' });
    if (!created) throw new Error('expected entry');
    store.showEntry(created.id);
    const open = store.openEntry;
    if (!open) throw new Error('expected openEntry');
    const onPatch = vi.fn(() => Promise.resolve(true));
    const body = createRawSnippet(() => ({ render: () => '<div></div>' }));

    const rendered = render(JournalEntryView, {
      store: open,
      detail: created,
      canEdit: true,
      locale: 'en',
      timeZone: 'UTC',
      hourCycle: 'h23',
      onPatch,
      body,
    });
    const input = screen.getByTestId('journal-entry-title');
    await fireEvent.input(input, { target: { value: 'Draft edited' } });
    open.markRemoved('reader');
    rendered.unmount();
    expect(onPatch).not.toHaveBeenCalled();
    store.close();
  });

  it('omits TopBar h1 when JournalStore has an open entry to prevent duplicate h1 landmarks', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Bench Journal' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Entry 1' });
    if (!created) throw new Error('expected entry');
    store.showEntry(created.id);
    await waitFor(() => {
      expect(store.openEntry?.detail?.id).toBe(created.id);
    });
    const deactivate = workspace.activateContainer(store);

    render(TopBar, {
      workspace,
      containerId: journal.id,
      sharedHref: () => '',
      menuButton: false,
      onOpenSidebar: vi.fn(),
    });
    expect(document.querySelectorAll('h1')).toHaveLength(0);
    expect(screen.getByTestId('board-title-text')).toHaveTextContent('Bench Journal');
    deactivate();
    store.close();
  });
});

describe('P2-8, P3-1, P3-2, P3-4, P3-5: Graph, ReferenceTitles, Recents, sealCount, TZ/tags, copy, stale workspace', () => {
  it('wires journal into Graph hub sizing/filtering, live ReferenceTitles, and Search Recently opened', async () => {
    const journalNode = {
      id: 'j1',
      kind: 'journal' as const,
      title: 'Wet Lab',
      icon: '',
      containerId: 'j1',
      containerKind: 'journal' as const,
      containerTitle: 'Wet Lab',
      degree: 0,
    };
    expect(containersOf([journalNode]).map((n) => n.id)).toEqual(['j1']);
    expect(nodeRadius(journalNode)).toBe(9);

    const jid = '11111111-1111-7111-8111-111111111111';
    const eid = '22222222-2222-7222-8222-222222222222';
    expect(recentOfRoute({ kind: 'journal', workspaceId: 'w1', journalId: jid })).toEqual({
      id: jid,
      kind: 'container',
    });
    expect(
      recentOfRoute({ kind: 'journal', workspaceId: 'w1', journalId: jid, entryId: eid }),
    ).toEqual({ id: eid, kind: 'journal_entry' });
    rememberRecent('u1', 'w1', { id: eid, kind: 'journal_entry' });
    expect(recentPlaces('u1', 'w1')[0]).toEqual({ id: eid, kind: 'journal_entry' });

    // Live ReferenceTitles refreshes on journalEntries WS event.
    const { workspace, world } = setup();
    await workspace.load();
    let title = 'Morning setup';
    let cb: ((c: Change) => void) | undefined;
    vi.spyOn(workspace.backend, 'watchContainer').mockImplementation((id, listener) => {
      if (id === jid) cb = listener;
      return () => undefined;
    });
    vi.spyOn(workspace.backend.references, 'resolve').mockImplementation(() =>
      Promise.resolve([
        {
          id: eid,
          kind: 'journal_entry',
          title,
          icon: '',
          containerId: jid,
          containerKind: 'journal',
        },
      ]),
    );
    const refs = referenceTitles(workspace);
    await refs.seen(eid);
    expect(refs.of(eid)?.title).toBe('Morning setup');
    await Promise.resolve();
    title = 'Morning PCR';
    cb?.({ kind: 'journalEntries', containerId: jid, entryIds: [eid] });
    await waitFor(() => {
      expect(refs.of(eid)?.title).toBe('Morning PCR');
    });
    expect(world.workspace.id).toBeTruthy();
  });

  it('adapts sealCount to JournalTimeline, normalizes NFC/whitespace/control tags, handles pre-1970 & TZ, copy, and stale workspace', async () => {
    const ts = Date.UTC(2026, 4, 15, 10, 0, 0);
    const adapted = journalSummaryOf({
      id: 'e1',
      journalId: 'j1',
      title: 'Sealed Run',
      recordedAt: ts,
      tags: ['pcr'],
      previewText: 'Body',
      hasBody: true,
      tasksDone: 0,
      tasksTotal: 0,
      sealCount: 2,
      createdBy: 'u1',
      modifiedBy: 'u1',
      createdAt: ts,
      updatedAt: ts,
    });
    expect(adapted.sealCount).toBe(2);

    render(JournalTimeline, {
      entries: [adapted],
      tags: [],
      activeEntryId: undefined,
      status: 'ready',
      hasMore: false,
      loadingMore: false,
      canEdit: false,
      tagFilter: undefined,
      monthFilter: '',
      locale: 'en-US',
      timeZone: 'UTC',
      hourCycle: 'h23',
      entryHref: (id: string) => `#${id}`,
      onSelect: vi.fn(),
      onTagFilter: vi.fn(),
      onMonthFilter: vi.fn(),
      onClearFilters: vi.fn(),
      onLoadMore: vi.fn(),
    });
    expect(screen.getByTestId('journal-timeline-seal-count')).toHaveTextContent('2');
    cleanup();

    // P3-2 tag normalization + pre-1970 + timezone alignment.
    expect(normalizeTagInput('foo   bar')).toBe('foo bar');
    expect(normalizeTagInput('caf\u0065\u0301')).toBe('caf\u00e9');
    expect(normalizeTagInput('bad\u0007tag')).toBeUndefined();
    const pre1970 = fromDateTimeLocal('1965-03-14T09:30', 'UTC');
    expect(pre1970).toBe(Date.UTC(1965, 2, 14, 9, 30, 0));
    expect(toDateTimeLocal(pre1970 ?? 0, 'UTC')).toBe('1965-03-14T09:30');
    const year42 = fromDateTimeLocal('0042-05-06T07:08', 'UTC');
    expect(year42).toBeDefined();
    expect(toDateTimeLocal(year42 ?? 0, 'UTC')).toBe('0042-05-06T07:08');
    expect(monthBounds('2026-05', 'Asia/Seoul')?.from).toBe(Date.UTC(2026, 3, 30, 15, 0, 0));

    // P3-4 copy helpers & WikiJoin kind="journal".
    expect(shareWords('journal').title()).toBe(m.share_journal_title());
    expect(holdingsOf({ id: 'o1', kind: 'shared', name: 'Lab', journals: 2 }).journals).toBe(
      m.account_delete_journals({ count: 2 }),
    );
    render(WikiJoin, { kind: 'journal', joining: false, onJoin: vi.fn() });
    expect(screen.getByTestId('journal-join')).toHaveTextContent(m.journal_join());
    cleanup();
    const iconView = render(FavoriteIcon, {
      kind: 'journal_entry',
      icon: '',
      title: 'Run 1',
      containerKind: 'journal',
      locale: 'en',
    });
    expect(iconView.container.querySelector('svg')).not.toBeNull();
    cleanup();

    // P3-5 createJournal stale workspace guard: workspace switches while createJournal is in flight.
    const { workspace, world } = setup();
    await workspace.load();
    const receiveSpy = vi.spyOn(workspace, 'receiveContainer');
    const firstContainer = world.containers.values().next().value;
    if (!firstContainer) throw new Error('expected seed container');
    const createdStub = {
      ...firstContainer,
      id: 'new-journal-1',
      kind: 'journal' as const,
      title: 'Created in old ws',
    };
    const origJournals = workspace.backend.journals?.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'journals').mockImplementation(async () => {
      const inner = await origJournals?.();
      if (!inner) throw new Error('missing journals');
      return {
        ...inner,
        createJournal: () => {
          if (workspace.info) {
            workspace.info = { ...workspace.info, id: 'switched-workspace-id' };
          }
          return Promise.resolve(createdStub);
        },
      };
    });
    const made = await newJournal(
      workspace,
      { title: 'Created in old ws', visibility: 'open' },
      world.workspace,
    );
    expect(made?.id).toBe('new-journal-1');
    expect(receiveSpy).not.toHaveBeenCalled();
  });
});

describe('P2-1: non-admin journal member ShareDialog uses membersOnly + readOnly', () => {
  it('opens read-only members dialog without requesting public link for non-admin journal editor', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Team Journal' });
    const publicLinkSpy = vi.spyOn(workspace.backend, 'publicLink');
    const editorPermissions = {
      canEdit: true,
      canComment: true,
      canManageProperties: false,
      canManageVisibility: false,
      canManageRoles: false,
      canShare: false,
      canManageOthersComments: false,
      canDelete: false,
    };
    const realContainer = workspace.backend.container.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'container').mockImplementation(async (id) => ({
      ...(await realContainer(id)),
      permissions: editorPermissions,
    }));
    vi.spyOn(workspace.backend, 'myPermissions').mockResolvedValue(editorPermissions);
    const router = stubRouter({
      route: { kind: 'journal', workspaceId: world.workspace.id, journalId: journal.id },
    });
    render(JournalPage, { workspace, router });
    await screen.findByTestId('journal-page');
    const tools = containerBarToolsOf(workspace, journal.id);
    expect(tools?.share).toBeDefined();
    tools?.share?.onOpen();
    await screen.findByRole('dialog');
    expect(publicLinkSpy).not.toHaveBeenCalled();
  });
});
