/**
 * Blue-Team R2 regression suite for Wave 29C (`PR #284` / `-t3`):
 * - `[P1-N1]`: `JournalEntryStore.beforeBodyCloses` flushes dirty `MarkdownSourceEditor`
 *   drafts before entry switch, journal close, version save (`settleBody`), or `pagehide`.
 * - `[P2-N1]`: `JournalPage` transclusion host wiring + `'journal_entry'` support in
 *   `Transcluded`, `TransclusionBlock`, `ReferencePreviewHost`, and `transclusionChoices`,
 *   with strict 0% cross-embed isolation for personal `Diary` entries.
 * - `[P2-N2]`: `JournalStore.#markMissing()` sets `status = 'failed'` and `JournalPage`
 *   guards `entryId` sync on `!store.missing && status === 'ready'`, avoiding duplicate
 *   403/404s, preserving TopBar's `<h1>`, and keeping `joinManaged` single-load semantics.
 * - `[P3-N1]`: `JournalStore.loadMore` sequence guards in `catch`/`finally` + `loadingMore`
 *   reset in `reloadEntries`.
 * - `[P3-N3]`: `SharedJournalPage` off-page and filtered intra-journal `[[reference]]`
 *   title resolution and click navigation.
 * - `[P3-N4]`: Sealing a journal entry revision in `WikiRevisionsDialog` updates
 *   `JournalTimeline`'s `sealCount` badge immediately without double-counting counter-signs.
 */
import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet, tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import ReferencePreviewHost from '../../src/app/embedded/ReferencePreviewHost.svelte';
import TransclusionBlock from '../../src/app/embedded/TransclusionBlock.svelte';
import TransclusionHost from '../../src/app/embedded/TransclusionHost.svelte';
import JournalPage from '../../src/app/JournalPage.svelte';
import type { Router } from '../../src/app/router.svelte.ts';
import SharedJournalPage from '../../src/app/SharedJournalPage.svelte';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { transclusionChoices } from '$lib/features/card/body-transclusions.ts';
import MarkdownSourceEditor from '$lib/features/card/MarkdownSourceEditor.svelte';
import TopBar from '$lib/features/shell/TopBar.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  BackendError,
  type Backend,
  type BodyDoc,
  type JournalEntriesPage,
  type JournalEntryDetail,
  type SharedJournalApi,
} from '$lib/state/backend.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';
import { joinManaged } from '$lib/state/managed-container.ts';
import { acquireTranscluded, Transcluded } from '$lib/state/transcluded.svelte.ts';

import { setup } from '../state/support.ts';

const editors: Editor[] = [];

beforeEach(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })) as unknown as typeof window.matchMedia;
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(() => {
  cleanup();
  for (const ed of editors.splice(0)) ed.destroy();
  document.body.replaceChildren();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function stubRouter(overrides: Partial<Router> = {}): Router {
  const base = {
    basePath: '',
    route: { kind: 'shared' as const, boardId: 'j1', viewId: undefined, readToken: 'tok-1' },
    href: (target: {
      boardId?: string;
      viewId?: string;
      readToken?: string;
      journalId?: string;
      entryId?: string;
    }) =>
      target.journalId
        ? `/w/ws/journals/${target.journalId}/${target.entryId ?? ''}`
        : `/shared/${target.boardId ?? 'j1'}/${target.viewId ?? ''}?r=${target.readToken ?? ''}`,
    go: vi.fn(),
    openJournalEntry: vi.fn(),
    ...overrides,
  };
  return base as unknown as Router;
}

describe('[P1-N1] JournalEntryStore.beforeBodyCloses flushes dirty Markdown source edits', () => {
  it('flushes MarkdownSourceEditor drafts before settleBody, entry switch, and journal close', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Lab Journal' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const e1 = await store.createEntry({
      title: 'Run 1',
      body: {
        type: 'doc',
        content: [{ type: 'paragraph', content: [{ type: 'text', text: 'Initial observation' }] }],
      },
    });
    const e2 = await store.createEntry({ title: 'Run 2' });
    if (!e1 || !e2) throw new Error('expected entries');

    const events: string[] = [];
    vi.spyOn(workspace.backend, 'openDoc').mockImplementation((): BodyDoc => {
      const doc: BodyDoc = {
        state: { status: 'joined' } as BodyDoc['state'],
        retry: () => undefined,
        settle: () => {
          events.push('room:settled');
          return Promise.resolve();
        },
        close: () => {
          events.push('room:closed');
        },
      };
      return doc;
    });

    store.showEntry(e1.id);
    const open1 = store.openEntry;
    if (!open1) throw new Error('expected openEntry');
    await waitFor(() => {
      expect(open1.status).toBe('ready');
    });
    open1.openBody();

    const editor = new Editor({
      element: document.createElement('div'),
      extensions: bodyExtensions({ history: true, transclusion: { allowed: true } }),
      content: open1.body ?? { type: 'doc', content: [{ type: 'paragraph' }] },
      onUpdate: () => {
        events.push('editor:flushed');
      },
    });
    editors.push(editor);

    render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        leaving: (flush: () => void, hasDraft?: () => boolean) =>
          open1.beforeBodyCloses(flush, hasDraft),
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });

    // Switch into Markdown source mode and type uncommitted Markdown text.
    await fireEvent.keyDown(screen.getByTestId('rich'), {
      key: 'M',
      code: 'KeyM',
      ctrlKey: true,
      shiftKey: true,
    });
    await tick();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    await fireEvent.input(area, { target: { value: 'Initial observation\n\nFlushed on settle' } });

    // 1. Version save / pagehide calls store.settleBody(): flush MUST precede room:settled.
    events.length = 0;
    await store.settleBody();
    expect(events).toEqual(['editor:flushed', 'room:settled']);
    expect(JSON.stringify(editor.getJSON())).toContain('Flushed on settle');

    // 2. Further edit in Markdown source mode, then switch timeline entry: flush MUST precede room:closed.
    await fireEvent.input(area, {
      target: { value: 'Initial observation\n\nFlushed on entry switch' },
    });
    events.length = 0;
    store.showEntry(e2.id);
    expect(events).toEqual(['editor:flushed', 'room:closed']);
    expect(JSON.stringify(editor.getJSON())).toContain('Flushed on entry switch');
    store.close();
  });
});

describe('[P2-N1] Journal transclusions, hover previews, and strict Diary exclusion', () => {
  it('supports journal_entry in Transcluded, TransclusionBlock, ReferencePreviewHost, transclusionChoices, and JournalPage while excluding Diary', async () => {
    const { workspace, world, backend } = setup();
    await workspace.load();
    const me = world.users.get(backend.userId);
    const api = await workspace.backend.journals?.();
    if (!api || !me) throw new Error('missing seed');

    const journal = await api.createJournal(world.workspace.id, { title: 'Bench Log' });
    workspace.receiveContainer(journal);
    const targetEntry = await api.createEntry(journal.id, {
      title: 'Buffer Recipe',
      body: {
        type: 'doc',
        content: [
          {
            type: 'heading',
            attrs: { level: 2 },
            content: [{ type: 'text', text: 'Reagents' }],
          },
          {
            type: 'paragraph',
            content: [
              { type: 'text', text: 'Prepared by ' },
              { type: 'mention', attrs: { userId: me.id } },
              { type: 'text', text: ': 50 mM Tris-HCl.' },
            ],
          },
        ],
      },
    });
    const hostEntry = await api.createEntry(journal.id, {
      title: 'Experiment Run',
      body: {
        type: 'doc',
        content: [{ type: 'transclusion', attrs: { id: targetEntry.id } }],
      },
    });

    // Insert a Diary block in world to verify 0% cross-embed / transclusion leakage.
    const diaryId = '01950000-0000-7000-8000-00000000d1a1';
    const diaryEntryId = '01950000-0000-7000-8000-00000000d1a2';
    world.containers.set(diaryId, {
      ...journal,
      id: diaryId,
      kind: 'diary',
      title: 'Private Diary',
      visibility: 'private',
    });
    world.blocks.set(diaryEntryId, {
      id: diaryEntryId,
      containerId: diaryId,
      parentId: '',
      type: 'entry',
      title: '2026-05-15',
      fields: { date: '2026-05-15' },
      body: {
        type: 'doc',
        content: [{ type: 'paragraph', content: [{ type: 'text', text: 'Secret diary body' }] }],
      },
      createdBy: me.id,
      modifiedBy: me.id,
      createdAt: Date.now(),
      updatedAt: Date.now(),
    });

    // 1. Diary entry resolves strictly to `unseen` and is excluded from `![[` choices.
    const diaryTranscluded = new Transcluded(workspace, diaryEntryId);
    await diaryTranscluded.read();
    expect(diaryTranscluded.state.status).toBe('unseen');
    diaryTranscluded.stop();

    const choices = await transclusionChoices(workspace, '', hostEntry.id);
    expect(choices.some((c) => c.value === targetEntry.id)).toBe(true);
    expect(choices.some((c) => c.value === hostEntry.id)).toBe(false);
    expect(choices.some((c) => c.value === diaryEntryId)).toBe(false);
    const headingChoices = await transclusionChoices(workspace, 'Buffer#Rea', hostEntry.id);
    expect(headingChoices.map((c) => c.value)).toContain(`${targetEntry.id}#Reagents`);

    // 2. Transcluded & depth-capped TransclusionBlock resolve journal_entry and refresh on WS journalEntries.
    const lease = acquireTranscluded(workspace, targetEntry.id);
    await lease.ensure();
    expect(lease.read.state.status).toBe('shown');
    lease.release();

    const deepView = render(TransclusionBlock, {
      props: {
        workspace,
        target: { id: targetEntry.id },
        verdict: 'deep',
        nested: () => () => undefined,
      },
    });
    await waitFor(() => {
      expect(deepView.getByTestId('transclusion').getAttribute('data-transclusion-state')).toBe(
        'shown',
      );
    });
    deepView.unmount();

    // 3. ReferencePreviewHost shows hover/focus popover with journal entry kind label.
    const previewView = render(ReferencePreviewHost, { props: { workspace } });
    const chipHost = document.createElement('div');
    chipHost.innerHTML = `<span data-reference data-state="shown" data-block-id="${targetEntry.id}"><a href="/x">Buffer Recipe</a></span>`;
    document.body.append(chipHost);
    chipHost.querySelector('a')?.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    await waitFor(() => {
      const pop = screen.getByTestId('reference-preview');
      expect(pop.textContent).toContain('Buffer Recipe');
      expect(pop.textContent).toContain('50 mM Tris-HCl');
      expect(pop.textContent).toContain(m.editor_reference_journal_entry());
      expect(pop.textContent).toContain(me.name ?? me.username);
    });
    previewView.unmount();
    chipHost.remove();

    // 4. JournalPage wires embeddedTransclusions onto CardBody so embedded transclusions render shown.
    const router = stubRouter({
      route: {
        kind: 'journal',
        workspaceId: world.workspace.id,
        journalId: journal.id,
        entryId: hostEntry.id,
      },
    });
    render(TransclusionHost, { props: { workspace } });
    render(JournalPage, { props: { workspace, router } });
    await waitFor(() => {
      const block = screen.getByTestId('transclusion');
      expect(block.getAttribute('data-transclusion-state')).toBe('shown');
      expect(block.textContent).toContain('50 mM Tris-HCl');
    });
  });
});

describe('[P2-N2] Direct /journals/{id}/{entryId} on unjoined private journal', () => {
  it('sets status=failed, does not open entry or drop TopBar h1, and joins cleanly without duplicate load', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, {
      title: 'Restricted Clinical Log',
      visibility: 'private',
    });
    const entry = await api.createEntry(journal.id, { title: 'Patient Sample 1' });

    let allowed = false;
    let listEntriesCalls = 0;
    const getEntrySpy = vi.fn((jid: string, eid: string) =>
      allowed
        ? api.getEntry(jid, eid)
        : Promise.reject(new BackendError(403, { detail: 'not a member' })),
    );
    const origJournals = workspace.backend.journals?.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'journals').mockImplementation(async () => {
      const inner = await origJournals?.();
      if (!inner) throw new Error('missing journals');
      return {
        ...inner,
        listEntries: (jid, q) => {
          listEntriesCalls += 1;
          return allowed
            ? inner.listEntries(jid, q)
            : Promise.reject(new BackendError(403, { detail: 'not a member' }));
        },
        listTags: (jid) =>
          allowed
            ? inner.listTags(jid)
            : Promise.reject(new BackendError(403, { detail: 'not a member' })),
        getEntry: getEntrySpy,
      };
    });

    const router = stubRouter({
      route: {
        kind: 'journal',
        workspaceId: world.workspace.id,
        journalId: journal.id,
        entryId: entry.id,
      },
    });
    render(TopBar, {
      workspace,
      containerId: journal.id,
      sharedHref: () => '',
      menuButton: false,
      onOpenSidebar: vi.fn(),
    });
    render(JournalPage, { workspace, router });

    await screen.findByTestId('journal-managed');
    const active = workspace.activeContainer;
    if (!(active instanceof JournalStore)) throw new Error('expected active JournalStore');

    // Must remain failed + missing with no openEntry, zero unauthorized getEntry calls, and exactly 1 <h1>.
    expect(active.missing).toBe(true);
    expect(active.status).toBe('failed');
    expect(active.openEntry).toBeUndefined();
    expect(getEntrySpy).not.toHaveBeenCalled();
    expect(listEntriesCalls).toBe(1);
    expect(document.querySelectorAll('h1')).toHaveLength(1);

    // If post-join load still fails with 403, joinManaged must return false.
    expect(await joinManaged(active, () => true)).toBe(false);
    expect(listEntriesCalls).toBe(2);

    // Clicking Join on ManagedContainer succeeds with a single post-join load() and opens entryId.
    allowed = true;
    await fireEvent.click(await screen.findByRole('button', { name: m.app_board_managed_join() }));
    await waitFor(() => {
      expect(screen.getByTestId('journal-page')).toBeVisible();
      expect(active.openEntry?.entryId).toBe(entry.id);
    });
    expect(listEntriesCalls).toBe(3);
  });
});

describe('[P3-N1] JournalStore.loadMore sequence guards and reloadEntries reset', () => {
  it('resets loadingMore on reloadEntries and ignores stale loadMore catch/finally', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'Paged Log' });
    const e1 = await api.createEntry(journal.id, {
      title: 'Entry 1',
      recordedAt: 2_000,
      tags: ['pcr'],
    });
    const store = new JournalStore(workspace, journal.id);

    let rejectFirstMore: ((err: Error) => void) | undefined;
    let resolveSecondMore: ((page: JournalEntriesPage) => void) | undefined;
    let moreCount = 0;
    const origJournals = workspace.backend.journals?.bind(workspace.backend);
    vi.spyOn(workspace.backend, 'journals').mockImplementation(async () => {
      const inner = await origJournals?.();
      if (!inner) throw new Error('missing journals');
      return {
        listTags: (jid: string) => inner.listTags(jid),
        createJournal: inner.createJournal.bind(inner),
        getEntry: inner.getEntry.bind(inner),
        createEntry: inner.createEntry.bind(inner),
        patchEntry: inner.patchEntry.bind(inner),
        deleteEntry: inner.deleteEntry.bind(inner),
        deletedEntries: inner.deletedEntries.bind(inner),
        restoreEntry: inner.restoreEntry.bind(inner),
        bodyVersions: inner.bodyVersions,
        listEntries: (_jid, query) => {
          if (query?.beforeId) {
            moreCount += 1;
            if (moreCount === 1) {
              return new Promise((_, reject) => {
                rejectFirstMore = reject;
              });
            }
            return new Promise((resolve) => {
              resolveSecondMore = resolve;
            });
          }
          return Promise.resolve({
            entries: [
              {
                ...e1,
                previewText: '',
                hasBody: false,
                tasksDone: 0,
                tasksTotal: 0,
                sealCount: 0,
              },
            ],
            hasMore: true,
            nextBeforeRecordedAt: e1.recordedAt,
            nextBeforeId: e1.id,
          });
        },
      };
    });

    const reportSpy = vi.spyOn(workspace, 'report');
    await store.load();
    const firstMore = store.loadMore();
    await waitFor(() => {
      expect(store.loadingMore).toBe(true);
      expect(rejectFirstMore).toBeDefined();
    });

    // Changing filter calls reloadEntries(), which must reset loadingMore immediately.
    const reload = store.reloadEntries();
    expect(store.loadingMore).toBe(false);
    await reload;

    // Start a fresh loadMore; rejecting the stale first loadMore must neither report nor clear loadingMore.
    const secondMore = store.loadMore();
    await waitFor(() => {
      expect(store.loadingMore).toBe(true);
      expect(resolveSecondMore).toBeDefined();
    });
    rejectFirstMore?.(new Error('stale network failure'));
    await firstMore;
    expect(reportSpy).not.toHaveBeenCalled();
    expect(store.loadingMore).toBe(true);

    resolveSecondMore?.({ entries: [], hasMore: false });
    await secondMore;
    expect(store.loadingMore).toBe(false);
    store.close();
  });
});

describe('[P3-N3] SharedJournalPage off-page and filtered intra-journal references', () => {
  it('resolves off-page reference titles via getEntry, preserves filtered titles, and navigates on click', async () => {
    const entryAId = '11111111-1111-7111-8111-111111111111';
    const offPageId = '44444444-4444-7444-8444-444444444444';
    const goneId = '55555555-5555-7555-8555-555555555555';
    const ts = Date.UTC(2026, 4, 10, 10, 0, 0);
    const detailOf = (
      id: string,
      title: string,
      body: DocNode | null = null,
    ): JournalEntryDetail => ({
      id,
      journalId: 'j1',
      title,
      recordedAt: ts,
      tags: ['pcr'],
      body,
      createdBy: '',
      modifiedBy: '',
      createdAt: ts,
      updatedAt: ts,
    });

    const detailA = detailOf(entryAId, 'Page 1 Entry', {
      type: 'doc',
      content: [
        {
          type: 'paragraph',
          content: [
            { type: 'reference', attrs: { id: offPageId } },
            { type: 'text', text: ' ' },
            { type: 'reference', attrs: { id: goneId } },
          ],
        },
      ],
    });
    const detailOffPage = detailOf(offPageId, 'Archived Entry #75');

    const sharedJournal: SharedJournalApi = {
      listEntries: () =>
        Promise.resolve({
          entries: [
            {
              ...detailA,
              previewText: '',
              hasBody: true,
              tasksDone: 0,
              tasksTotal: 0,
              sealCount: 0,
            },
          ],
          hasMore: true,
          nextBeforeRecordedAt: ts,
          nextBeforeId: entryAId,
        }),
      getEntry: (id) => {
        if (id === entryAId) return Promise.resolve(detailA);
        if (id === offPageId) return Promise.resolve(detailOffPage);
        return Promise.reject(new BackendError(404, { detail: 'gone' }));
      },
      listTags: () => Promise.resolve([{ tag: 'pcr', count: 1 }]),
    };

    const goSpy = vi.fn();
    const router = stubRouter({
      route: { kind: 'shared', boardId: 'j1', viewId: entryAId, readToken: 'tok-1' },
      go: goSpy,
    });
    const backend = { sharedJournal: () => Promise.resolve(sharedJournal) } as unknown as Backend;
    render(SharedJournalPage, { backend, containerId: 'j1', locale: 'en', router });

    await waitFor(() => {
      const chips = document.querySelectorAll<HTMLElement>('span[data-reference]');
      expect(chips).toHaveLength(2);
      expect(chips[0]?.dataset.state).toBe('shown');
      expect(chips[0]?.textContent).toContain('Archived Entry #75');
      expect(chips[1]?.dataset.state).toBe('unseen');
    });

    const link = document.querySelector<HTMLAnchorElement>('span[data-reference] a');
    if (!link) throw new Error('expected off-page reference link');
    await fireEvent.click(link);
    expect(goSpy).toHaveBeenCalledWith({ boardId: 'j1', viewId: offPageId, readToken: 'tok-1' });
  });
});

describe('[P3-N4] JournalPage updates JournalTimeline sealCount immediately on ELN seal', () => {
  it('increments timeline sealCount when a revision is sealed in WikiRevisionsDialog without double-counting counter-signs', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected journals api');
    const journal = await api.createJournal(world.workspace.id, { title: 'ELN Notebook' });
    const entry = await api.createEntry(journal.id, {
      title: 'Assay 42',
      body: {
        type: 'doc',
        content: [{ type: 'paragraph', content: [{ type: 'text', text: 'OD600 = 0.62' }] }],
      },
    });
    const router = stubRouter({
      route: {
        kind: 'journal',
        workspaceId: world.workspace.id,
        journalId: journal.id,
        entryId: entry.id,
      },
    });

    render(JournalPage, { workspace, router });
    await screen.findByTestId('journal-page');
    expect(screen.queryByTestId('journal-timeline-seal-count')).toBeNull();

    // Open revisions dialog, select v1, switch to Seal tab, and seal v1.
    await fireEvent.click(screen.getByTestId('journal-entry-revisions'));
    const versionBtn = await waitFor(() => {
      const btn = document.querySelector<HTMLElement>('[data-version="1"]');
      if (!btn) throw new Error('waiting for v1');
      return btn;
    });
    await fireEvent.click(versionBtn);
    await fireEvent.click(await screen.findByTestId('wiki-rev-tab-seal'));
    await fireEvent.click(await screen.findByTestId('wiki-seal-submit'));

    await waitFor(() => {
      expect(screen.getByTestId('journal-timeline-seal-count')).toHaveTextContent('1');
    });

    // Updating an existing seal (counter-sign) must not double-count sealCount.
    const active = workspace.activeContainer;
    if (!(active instanceof JournalStore)) throw new Error('expected active JournalStore');
    active.noteEntrySealed(entry.id, { isNew: false, knownTotal: 1 });
    await tick();
    expect(screen.getByTestId('journal-timeline-seal-count')).toHaveTextContent('1');
  });
});
