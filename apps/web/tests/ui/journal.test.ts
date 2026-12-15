/**
 * Wave 29C Journal & Diary separation UI/state tests:
 * - `newKinds` offers Journal in both personal & shared workspaces, Diary in personal only.
 * - Calm `ko.json` / `en.json` naming (`다이어리` vs `저널`) with zero boastful privacy slogans.
 * - `JournalStore` + `MemoryJournals`: multi-entry same-day timeline, reverse-chronological
 *   ordering, backdating, normalized tag counts & filtering, month filtering, keyset pagination,
 *   and trash/restore lifecycle.
 * - `JournalTimeline` & `JournalEntryView` rendering without Diary mood/weather/place widgets.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { createRawSnippet } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  addNormalizedTag,
  groupEntriesByDay,
  normalizeTagInput,
} from '$lib/features/journal/journal-helpers.ts';
import JournalEntryView from '$lib/features/journal/JournalEntryView.svelte';
import JournalScreen from '$lib/features/journal/JournalScreen.svelte';
import JournalTimeline from '$lib/features/journal/JournalTimeline.svelte';
import { overlayDepth } from '$lib/layout/back.svelte.ts';
import { pane } from '$lib/layout/room.svelte.ts';
import { JOURNAL_MAX_TAGS, JOURNAL_TAG_MAX_CHARS, monthBounds } from '$lib/state/journal-types.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';
import { newKinds } from '$lib/state/new-container.ts';

import { setup } from '../state/support.ts';

afterEach(cleanup);

const MESSAGES_DIR = path.resolve(import.meta.dirname, '../../messages');

function loadMessages(locale: 'ko' | 'en'): Record<string, string> {
  return JSON.parse(readFileSync(path.join(MESSAGES_DIR, `${locale}.json`), 'utf8')) as Record<
    string,
    string
  >;
}

describe('Diary vs Journal naming and calm copy', () => {
  it('offers Journal in both personal and shared spaces, and Diary in personal space only', () => {
    const { workspace } = setup();
    const sharedKinds = newKinds(workspace, false);
    const personalKinds = newKinds(workspace, true);

    expect(sharedKinds).toContain('journal');
    expect(sharedKinds).not.toContain('diary');
    expect(personalKinds).toContain('journal');
    expect(personalKinds).toContain('diary');
  });

  it('distinguishes 다이어리 and 저널 cleanly with zero defensive privacy slogans', () => {
    const ko = loadMessages('ko');
    const en = loadMessages('en');

    expect(ko.new_kind_diary).toBe('다이어리');
    expect(ko.new_kind_journal).toBe('저널');
    expect(en.new_kind_diary).toBe('Diary');
    expect(en.new_kind_journal).toBe('Journal');

    // Removed defensive privacy popover keys stay deleted in both locales.
    for (const removed of [
      'own_space_privacy_trigger',
      'own_space_privacy_title',
      'own_space_privacy_no_admins',
      'own_space_privacy_no_ai',
      'own_space_privacy_links',
    ]) {
      expect(Object.hasOwn(ko, removed), `ko.${removed}`).toBe(false);
      expect(Object.hasOwn(en, removed), `en.${removed}`).toBe(false);
    }

    const auditedKeys = [
      'new_kind_diary_hint',
      'new_kind_journal_hint',
      'org_ai_hint',
      'org_embeddings_hint',
      'org_embeddings_why_personal_space',
      'org_geo_hint',
      'org_webhooks_hint',
      'account_calendar_feed_hint',
      'account_privacy_archive_contents',
      'operator_scope_notice',
      'operator_erase_description',
      'migrate_obsidian_t3',
      'migrate_evernote_t3',
      'today_hub_diary_empty',
    ];
    for (const key of auditedKeys) {
      for (const value of [ko[key] ?? '', en[key] ?? '']) {
        expect(value, key).not.toMatch(
          /0%|원천 차단|5중|완벽하게|관리자도 열람 불가|기술적으로 열람|technically inaccessible|5-way|FORCE ROW LEVEL|행 수준 보안|플보시/iu,
        );
      }
      expect(ko[key] ?? '', `ko.${key}`).not.toContain('개인 공간');
    }

    // Canonical `내 공간` normalization across all Korean UI strings.
    for (const [key, value] of Object.entries(ko)) {
      expect(value, `ko.${key}`).not.toContain('개인 공간');
    }
    expect(Object.keys(ko).sort()).toEqual(Object.keys(en).sort());
  });

  it('has the importers name the diary as its screen does', () => {
    const ko = loadMessages('ko');
    const importers = Object.entries(ko).filter(([key]) =>
      /^(diary_import_|shell_import_count_)/u.test(key),
    );
    expect(importers.length).toBeGreaterThan(0);
    for (const [key, value] of importers) {
      expect(value, key).not.toContain('일기');
    }
  });
});

describe('Journal helpers (tags, grouping, month bounds)', () => {
  it('normalizes tags, strips leading hashes, deduplicates, and enforces bounds', () => {
    expect(normalizeTagInput('  ##PCR-Run  ')).toBe('pcr-run');
    expect(normalizeTagInput('   ###   ')).toBeUndefined();
    expect(normalizeTagInput('x'.repeat(JOURNAL_TAG_MAX_CHARS + 1))).toBeUndefined();

    let tags: string[] = [];
    for (let i = 0; i < JOURNAL_MAX_TAGS; i += 1) {
      const next = addNormalizedTag(tags, `#Tag-${i}`);
      expect(next).toBeDefined();
      tags = next ?? tags;
    }
    expect(tags).toHaveLength(JOURNAL_MAX_TAGS);
    expect(addNormalizedTag(tags, 'tag-0')).toBeUndefined();
    expect(addNormalizedTag(tags, 'overflow-tag')).toBeUndefined();
  });

  it('computes inclusive month bounds and groups same-day entries under one calendar header', () => {
    const bounds = monthBounds('2026-05');
    expect(bounds).toBeDefined();
    expect(bounds && bounds.to > bounds.from).toBe(true);
    expect(monthBounds('invalid')).toBeUndefined();

    const day1Morning = Date.UTC(2026, 4, 10, 1, 0, 0);
    const day1Evening = Date.UTC(2026, 4, 10, 11, 30, 0);
    const day2 = Date.UTC(2026, 4, 11, 2, 0, 0);
    const base = {
      journalId: 'j1',
      tags: [],
      previewText: '',
      hasBody: false,
      tasksDone: 0,
      tasksTotal: 0,
      sealCount: 0,
      createdBy: 'u1',
      modifiedBy: 'u1',
      createdAt: day1Morning,
      updatedAt: day1Morning,
    };
    const groups = groupEntriesByDay(
      [
        { ...base, id: 'e3', title: 'Next day', recordedAt: day2 },
        { ...base, id: 'e2', title: 'Evening', recordedAt: day1Evening },
        { ...base, id: 'e1', title: 'Morning', recordedAt: day1Morning },
      ],
      'UTC',
    );
    expect(groups.map((g) => [g.date, g.entries.map((e) => e.id)])).toEqual([
      ['2026-05-11', ['e3']],
      ['2026-05-10', ['e2', 'e1']],
    ]);
  });
});

describe('JournalStore + MemoryJournals lifecycle', () => {
  it('supports multiple entries on the same day, backdating, tag/month filters, keyset paging, and trash restore', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected MemoryJournals');

    const journal = await api.createJournal(world.workspace.id, {
      title: 'Wet Lab Notebook',
      visibility: 'open',
    });
    expect(journal.kind).toBe('journal');
    expect(journal.visibility).toBe('open');

    const store = new JournalStore(workspace, journal.id);
    await store.load();
    expect(store.status).toBe('ready');

    const tMorning = Date.UTC(2026, 4, 12, 9, 0, 0);
    const tNoon = Date.UTC(2026, 4, 12, 12, 30, 0);
    const tEvening = Date.UTC(2026, 4, 12, 18, 15, 0);
    const e1 = await store.createEntry({
      title: 'Morning setup',
      recordedAt: tMorning,
      tags: ['#PCR', 'Buffer'],
    });
    const e2 = await store.createEntry({
      title: 'Midday run',
      recordedAt: tNoon,
      tags: ['pcr'],
    });
    const e3 = await store.createEntry({
      title: 'Evening gel',
      recordedAt: tEvening,
      tags: ['imaging'],
    });
    if (!e1 || !e2 || !e3) throw new Error('expected three journal entries');

    // Reverse-chronological order across all 3 same-day entries.
    expect(store.entries.map((e) => e.title)).toEqual([
      'Evening gel',
      'Midday run',
      'Morning setup',
    ]);

    // Backdating moves Evening gel before Morning setup.
    await store.patchEntry(e3.id, { recordedAt: Date.UTC(2026, 3, 28, 10, 0, 0) });
    expect(store.entries.map((e) => e.title)).toEqual([
      'Midday run',
      'Morning setup',
      'Evening gel',
    ]);

    // Tag filter narrows to `pcr`, and clearFilters restores all 3.
    store.setTagFilter('pcr');
    await store.reloadEntries();
    expect(store.entries.map((e) => e.title)).toEqual(['Midday run', 'Morning setup']);
    expect(store.tags.find((t) => t.tag === 'pcr')?.count).toBe(2);

    store.clearFilters();
    await store.reloadEntries();
    expect(store.entries).toHaveLength(3);

    // Keyset pagination through the memory client with limit=2.
    const page1 = await api.listEntries(journal.id, { limit: 2 });
    expect(page1.entries).toHaveLength(2);
    expect(page1.hasMore).toBe(true);
    const page2 = await api.listEntries(journal.id, {
      limit: 2,
      beforeRecordedAt: page1.nextBeforeRecordedAt,
      beforeId: page1.nextBeforeId,
    });
    expect(page2.entries).toHaveLength(1);
    expect(page2.hasMore).toBe(false);

    // Soft-delete moves entry into journal trash; restore brings it back.
    expect(await store.deleteEntry(e2.id)).toBe(true);
    expect(store.entries.some((e) => e.id === e2.id)).toBe(false);
    const trashed = await store.deletedEntries();
    expect(trashed.map((t) => t.id)).toEqual([e2.id]);
    const restored = await store.restoreEntry(e2.id);
    expect(restored?.id).toBe(e2.id);
    expect(store.entries.some((e) => e.id === e2.id)).toBe(true);

    store.close();
  });
});

describe('JournalTimeline and JournalEntryView rendering', () => {
  it('renders multiple same-day entries and triggers creation and tag filtering', async () => {
    const onSelect = vi.fn();
    const onCreate = vi.fn();
    const onTagFilter = vi.fn();
    const day = Date.UTC(2026, 4, 15, 10, 0, 0);
    const base = {
      journalId: 'j1',
      previewText: '',
      hasBody: true,
      tasksDone: 0,
      tasksTotal: 0,
      sealCount: 0,
      createdBy: 'u1',
      modifiedBy: 'u1',
      createdAt: day,
      updatedAt: day,
    };

    render(JournalTimeline, {
      entries: [
        { ...base, id: 'e2', title: 'Afternoon notes', recordedAt: day + 7_200_000, tags: ['lab'] },
        { ...base, id: 'e1', title: 'Morning notes', recordedAt: day, tags: ['lab', 'pcr'] },
      ],
      tags: [
        { tag: 'lab', count: 2 },
        { tag: 'pcr', count: 1 },
      ],
      activeEntryId: 'e2',
      status: 'ready',
      hasMore: false,
      loadingMore: false,
      canEdit: true,
      tagFilter: undefined,
      monthFilter: '',
      locale: 'en-US',
      timeZone: 'UTC',
      hourCycle: 'h23',
      entryHref: (id: string) => `/w/ws/journals/j1/${id}`,
      onSelect,
      onCreate,
      onTagFilter,
      onMonthFilter: vi.fn(),
      onClearFilters: vi.fn(),
      onLoadMore: vi.fn(),
    });

    expect(document.querySelectorAll('[data-journal-day]')).toHaveLength(1);
    expect(screen.getAllByTestId('journal-timeline-item')).toHaveLength(2);
    await fireEvent.click(screen.getByTestId('journal-new-entry'));
    expect(onCreate).toHaveBeenCalledOnce();
    const pcrFilter = screen
      .getAllByTestId('journal-tag-filter')
      .find((el) => el.getAttribute('data-tag') === 'pcr');
    if (!pcrFilter) throw new Error('missing pcr tag filter button');
    await fireEvent.click(pcrFilter);
    expect(onTagFilter).toHaveBeenCalledWith('pcr');
  });

  it('edits tags on JournalEntryView and omits Diary mood/weather/place controls', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected MemoryJournals');
    const journal = await api.createJournal(world.workspace.id, { title: 'Dev Log' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Initial deploy', tags: ['release'] });
    if (!created) throw new Error('expected created entry');
    store.showEntry(created.id);
    if (!store.openEntry) throw new Error('expected open entry');
    const onPatch = vi.fn(() => Promise.resolve(true));
    const body = createRawSnippet(() => ({ render: () => '<div data-testid="stub-body"></div>' }));

    render(JournalEntryView, {
      store: store.openEntry,
      detail: created,
      canEdit: true,
      authorName: 'Ada',
      locale: 'en-US',
      timeZone: 'UTC',
      hourCycle: 'h23',
      onPatch,
      body,
    });

    expect(screen.getByTestId('journal-entry-title')).toHaveValue('Initial deploy');
    expect(screen.getByTestId('journal-entry-recorded-at')).toBeVisible();
    // Explicitly no Diary mood/weather/place widgets in Journal.
    expect(screen.queryByTestId('diary-mood')).toBeNull();
    expect(screen.queryByTestId('diary-weather')).toBeNull();
    expect(screen.queryByTestId('diary-place')).toBeNull();

    const tagInput = screen.getByTestId('journal-tag-input');
    await fireEvent.input(tagInput, { target: { value: '#Hotfix' } });
    await fireEvent.keyDown(tagInput, { key: 'Enter' });
    expect(onPatch).toHaveBeenCalledWith({ tags: ['release', 'hotfix'] });

    // Mobile Safari anti-zoom & touch target sizing on date/tag inputs while preserving desktop text-xs.
    const recordedAt = screen.getByTestId('journal-entry-recorded-at');
    expect(recordedAt.className).toContain('text-base');
    expect(recordedAt.className).toContain('fine:md:text-xs');
    expect(recordedAt.className).toContain('roomy:min-h-touch');
    expect(tagInput.className).toContain('text-base');
    expect(tagInput.className).toContain('fine:md:text-xs');
    expect(tagInput.className).toContain('roomy:min-h-touch');

    store.close();
  });

  it('retains a failed title draft across external updates and retries without wiping newer typing', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected MemoryJournals');
    const journal = await api.createJournal(world.workspace.id, { title: 'Draft Log' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Original' });
    if (!created) throw new Error('expected created entry');
    store.showEntry(created.id);
    if (!store.openEntry) throw new Error('expected open entry');

    const pending: ((ok: boolean) => void)[] = [];
    const onPatch = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          pending.push(resolve);
        }),
    );
    const body = createRawSnippet(() => ({ render: () => '<div data-testid="stub-body"></div>' }));

    const props = {
      store: store.openEntry,
      detail: created,
      canEdit: true,
      authorName: 'Ada',
      locale: 'en-US',
      timeZone: 'UTC',
      hourCycle: 'h23' as const,
      onPatch,
      body,
    };
    const { rerender } = render(JournalEntryView, { props });

    const input = screen.getByTestId<HTMLInputElement>('journal-entry-title');
    await fireEvent.input(input, { target: { value: 'Unsaved Draft' } });
    await fireEvent.blur(input);
    expect(onPatch).toHaveBeenCalledTimes(1);
    expect(onPatch).toHaveBeenLastCalledWith({ title: 'Unsaved Draft' });

    // First patch fails: draft must remain in the input even if detail rerenders.
    pending.shift()?.(false);
    await Promise.resolve();
    await rerender({ ...props, detail: { ...created, tags: ['synced'] } });
    expect(input).toHaveValue('Unsaved Draft');

    // Retry on blur, then type a newer title before the retry settles.
    await fireEvent.blur(input);
    expect(onPatch).toHaveBeenCalledTimes(2);
    await fireEvent.input(input, { target: { value: 'Newer Typing' } });
    pending.shift()?.(true);
    await Promise.resolve();
    expect(input).toHaveValue('Newer Typing');

    // Final blur saves the newer title and clears draft once acknowledged.
    await fireEvent.blur(input);
    expect(onPatch).toHaveBeenCalledTimes(3);
    expect(onPatch).toHaveBeenLastCalledWith({ title: 'Newer Typing' });
    pending.shift()?.(true);
    await Promise.resolve();
    await rerender({ ...props, detail: { ...created, title: 'Newer Typing' } });
    expect(input).toHaveValue('Newer Typing');

    store.close();
  });

  it('serializes overlapping title edits and preserves a revert to Original while Intermediate is in flight', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected MemoryJournals');
    const journal = await api.createJournal(world.workspace.id, { title: 'Serial Log' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Original' });
    if (!created) throw new Error('expected created entry');
    store.showEntry(created.id);
    if (!store.openEntry) throw new Error('expected open entry');

    const pending: ((ok: boolean) => void)[] = [];
    const onPatch = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          pending.push(resolve);
        }),
    );
    const body = createRawSnippet(() => ({ render: () => '<div data-testid="stub-body"></div>' }));
    render(JournalEntryView, {
      store: store.openEntry,
      detail: created,
      canEdit: true,
      authorName: 'Ada',
      locale: 'en-US',
      timeZone: 'UTC',
      hourCycle: 'h23',
      onPatch,
      body,
    });

    const input = screen.getByTestId<HTMLTextAreaElement>('journal-entry-title');

    // (a) Revert back to "Original" while "Intermediate" is in flight: must send "Original" after "Intermediate" resolves.
    await fireEvent.input(input, { target: { value: 'Intermediate' } });
    await fireEvent.blur(input);
    expect(onPatch).toHaveBeenCalledTimes(1);
    expect(onPatch).toHaveBeenLastCalledWith({ title: 'Intermediate' });

    await fireEvent.input(input, { target: { value: 'Original' } });
    await fireEvent.blur(input);
    // Must not start a concurrent overlapping PATCH or drop the revert against stale detail.title.
    expect(onPatch).toHaveBeenCalledTimes(1);

    pending.shift()?.(true);
    await waitFor(() => {
      expect(onPatch).toHaveBeenCalledTimes(2);
    });
    expect(onPatch).toHaveBeenLastCalledWith({ title: 'Original' });
    pending.shift()?.(true);
    await Promise.resolve();

    // (b) Two distinct edits "A" then "B" run serially without overlapping PATCHes.
    await fireEvent.input(input, { target: { value: 'A' } });
    await fireEvent.blur(input);
    expect(onPatch).toHaveBeenCalledTimes(3);
    expect(onPatch).toHaveBeenLastCalledWith({ title: 'A' });

    await fireEvent.input(input, { target: { value: 'B' } });
    await fireEvent.blur(input);
    expect(onPatch).toHaveBeenCalledTimes(3);

    pending.shift()?.(true);
    await waitFor(() => {
      expect(onPatch).toHaveBeenCalledTimes(4);
    });
    expect(onPatch).toHaveBeenLastCalledWith({ title: 'B' });
    pending.shift()?.(true);
    await Promise.resolve();

    store.close();
  });

  it('applies 16px mobile font and touch height to JournalTimeline month filter and restores opener focus on browser back', async () => {
    const { workspace, world } = setup();
    await workspace.load();
    const api = await workspace.backend.journals?.();
    if (!api) throw new Error('expected MemoryJournals');
    const journal = await api.createJournal(world.workspace.id, { title: 'Mobile Log' });
    const store = new JournalStore(workspace, journal.id);
    await store.load();
    const created = await store.createEntry({ title: 'Entry 1' });
    if (!created) throw new Error('expected created entry');
    store.showEntry(created.id);

    const prevColumns = document.documentElement.style.getPropertyValue('--container-columns');
    const prevWidth = pane.width;
    history.replaceState(null, '', '/w/ws/journals/j1/e1');
    document.documentElement.style.setProperty('--container-columns', '40rem');
    pane.width = 390;

    try {
      const missingEntry = createRawSnippet(() => ({ render: () => '<div></div>' }));
      const body = createRawSnippet(() => ({ render: () => '<div></div>' }));
      render(JournalScreen, {
        journal: store,
        entry: store.openEntry,
        entryHref: (id: string) => `/w/ws/journals/${journal.id}/${id}`,
        onOpenEntry: vi.fn(),
        missingEntry,
        body,
      });

      const opener = screen.getByTestId('journal-open-timeline');
      await fireEvent.click(opener);
      const monthInput = await screen.findByTestId('journal-month-filter');
      expect(monthInput.className).toContain('text-base');
      expect(monthInput.className).toContain('fine:md:text-xs');
      expect(monthInput.className).toContain('roomy:min-h-touch');

      await waitFor(() => {
        expect(overlayDepth(history.state)).toBe(1);
      });

      // Browser Back closes the drawer via closeDrawer() and restores focus to the opener.
      history.back();
      await waitFor(() => {
        expect(screen.queryByTestId('journal-timeline-drawer')).toBeNull();
      });
      await waitFor(() => {
        expect(opener).toHaveFocus();
      });
    } finally {
      pane.width = prevWidth;
      if (prevColumns) {
        document.documentElement.style.setProperty('--container-columns', prevColumns);
      } else {
        document.documentElement.style.removeProperty('--container-columns');
      }
      store.close();
    }
  });
});
