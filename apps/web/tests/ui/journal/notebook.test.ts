/**
 * The journal as a research notebook, on its screen over the memory backend: the timeline
 * narrowed by what its entries name, entries started from a template, and the entries shown
 * saved as a file.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import { TEXTS_AT_ONCE } from '$lib/features/journal/journal-bodies.svelte.ts';
import JournalScreen from '$lib/features/journal/JournalScreen.svelte';
import type { Journals, NewJournalEntryDraft } from '$lib/state/journal-types.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

import { setup, text } from '../../state/support.ts';

const saved: { name: string; blob: Blob }[] = [];

beforeEach(() => {
  let blob = new Blob();
  vi.spyOn(URL, 'createObjectURL').mockImplementation((made) => {
    if (made instanceof Blob) blob = made;
    return 'blob:made';
  });
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    saved.push({ name: this.download, blob });
  });
});

afterEach(() => {
  cleanup();
  saved.length = 0;
  vi.restoreAllMocks();
});

const day = (date: number): number => Date.UTC(2026, 10, date, 3);
const GEL: NewJournalEntryDraft = {
  title: 'Gel run',
  recordedAt: day(1),
  tags: ['pcr'],
  body: text('Bands at 300 bp #gel, as in [[Protocol A]]'),
};
const PRIMER: NewJournalEntryDraft = {
  title: 'Primer order',
  recordedAt: day(2),
  tags: ['orders'],
  body: text('Two sets for the next #gel'),
};

/** A journal with `drafts` on its screen, as the page of the app that is open. */
async function notebook(
  drafts: readonly NewJournalEntryDraft[] = [GEL, PRIMER],
  before: (api: Journals, store: JournalStore) => void = () => undefined,
) {
  const { workspace, world } = setup();
  await workspace.load();
  const api = await workspace.backend.journals?.();
  if (!api) throw new Error('expected journals api');
  const { id } = await api.createJournal(world.workspace.id, { title: 'Bench log' });
  for (const draft of drafts) await api.createEntry(id, draft);
  const store = new JournalStore(workspace, id);
  workspace.activateContainer(store);
  await store.load();
  before(api, store);
  const reads = vi.spyOn(api, 'getEntry');
  const empty = createRawSnippet(() => ({ render: () => '<div></div>' }));
  const onOpenEntry = vi.fn();
  const view = render(JournalScreen, {
    journal: store,
    entry: undefined,
    entryHref: (entryId: string) => `#${entryId}`,
    onOpenEntry,
    missingEntry: empty,
    body: empty,
  });
  return { api, onOpenEntry, reads, store, view, workspace, world };
}

const titles = (): string[] =>
  screen
    .queryAllByTestId('journal-timeline-item')
    .map((row) => row.querySelector('.font-medium')?.textContent.trim() ?? '');
const chip = (name: string): HTMLElement => screen.getByRole('button', { name });

it('narrows by what the texts name, and lets go of it all at once', async () => {
  const { store } = await notebook();
  const [primer] = store.entries;
  if (!primer) throw new Error('expected an entry');
  store.noteEntrySealed(primer.id, { isNew: true });

  await fireEvent.click(await screen.findByRole('button', { name: 'Protocol A 1' }));
  expect(titles()).toEqual(['Gel run']);
  expect(screen.queryByRole('button', { name: /orders/ })).toBeNull();
  await fireEvent.click(chip('Protocol A 1'));

  await fireEvent.click(chip('#gel 2'));
  expect(titles()).toEqual(['Primer order', 'Gel run']);
  const search = screen.getByTestId('journal-filter-search');
  await fireEvent.input(search, { target: { value: 'order' } });
  await fireEvent.click(screen.getByTestId('journal-filter-sealed'));
  expect(titles()).toEqual(['Primer order']);
  expect(screen.getByTestId('journal-filter-count')).toHaveTextContent(
    'Filters: 3 · Shown: 1 of 2',
  );

  await fireEvent.input(search, { target: { value: 'nowhere' } });
  expect(screen.getByTestId('journal-timeline-empty')).toHaveTextContent('No entries match');
  expect(screen.getByTestId('journal-export-md')).toBeDisabled();
  await fireEvent.click(screen.getByTestId('journal-clear-filters'));
  expect(titles()).toEqual(['Primer order', 'Gel run']);
  expect(search).toHaveValue('');
  expect(screen.queryByTestId('journal-clear-filters')).toBeNull();
});

it('reads a text again once it has changed, and forgets one that was emptied', async () => {
  const { api, store } = await notebook([GEL]);
  await screen.findByRole('button', { name: 'Protocol A 1' });
  const id = store.entries[0]?.id ?? '';
  await api.patchEntry(store.journalId, id, { body: text('[[Protocol B]]') });
  await store.reloadEntries();
  await screen.findByRole('button', { name: 'Protocol B 1' });
  await api.patchEntry(store.journalId, id, { body: null });
  await store.reloadEntries();
  await waitFor(() => {
    expect(screen.queryByTestId('journal-reference-filters')).toBeNull();
  });
});

it('takes no filter along to another journal', async () => {
  const { store, view, workspace, api, world } = await notebook();
  await fireEvent.click(await screen.findByRole('button', { name: '#orders 1' }));
  const other = await api.createJournal(world.workspace.id, { title: 'Other' });
  await api.createEntry(other.id, { title: 'Elsewhere' });
  const next = new JournalStore(workspace, other.id);
  await next.load();
  await view.rerender({ journal: next });
  expect(titles()).toEqual(['Elsewhere']);
  expect(screen.queryByTestId('journal-clear-filters')).toBeNull();
  store.close();
});

it('asks the server for a tag that entries not loaded have', async () => {
  const many = Array.from({ length: 51 }, (_, at) => ({
    title: `Day ${at}`,
    recordedAt: day(3) + at,
  }));
  const { store } = await notebook([GEL, ...many]);
  expect(store.hasMore).toBe(true);
  expect(titles()).not.toContain('Gel run');
  await fireEvent.click(chip('#pcr 1'));
  await waitFor(() => {
    expect(titles()).toEqual(['Gel run']);
  });
  await fireEvent.click(chip('#pcr 1'));
  await waitFor(() => {
    expect(titles()).toHaveLength(50);
  });
});

it('reads a few texts at a time, and reads on when asked after one could not be', async () => {
  const drafts = Array.from({ length: 12 }, () => ({ body: text('#gel') }));
  let [open, most, isDown] = [0, 0, true];
  await notebook(drafts, (api) => {
    const read = api.getEntry.bind(api);
    vi.spyOn(api, 'getEntry').mockImplementation(async (journalId, entryId) => {
      most = Math.max(most, (open += 1));
      await Promise.resolve();
      open -= 1;
      if (isDown) throw new BackendError(503);
      return read(journalId, entryId);
    });
  });
  const retry = await screen.findByRole('button', { name: 'Try again' });
  expect(screen.queryByRole('button', { name: /#gel/ })).toBeNull();
  isDown = false;
  await fireEvent.click(retry);
  await screen.findByRole('button', { name: '#gel 12' });
  expect(most).toBe(TEXTS_AT_ONCE);
  expect(screen.queryByRole('alert')).toBeNull();
});

it('starts an entry from a template', async () => {
  const { store, api, onOpenEntry } = await notebook([]);
  const [opener] = screen.getAllByTestId('journal-template-open');
  if (!opener) throw new Error('expected a picker');
  await fireEvent.click(opener);
  await fireEvent.click(await screen.findByRole('button', { name: /Decision record/ }));
  await waitFor(() => {
    expect(onOpenEntry).toHaveBeenCalledOnce();
  });
  const [made] = store.entries;
  const { body } = await api.getEntry(store.journalId, made?.id ?? '');
  const headings = body?.content?.filter(({ type }) => type === 'heading') ?? [];
  expect(headings.map((node: DocNode) => node.content?.[0]?.text)).toEqual([
    'Context',
    'Options considered',
    'Decision',
    'Consequences',
  ]);
});

it('offers no template to who may only read', async () => {
  await notebook([], (_, store) => {
    vi.spyOn(store, 'canEdit', 'get').mockReturnValue(false);
  });
  expect(screen.getByTestId('journal-empty')).toBeVisible();
  expect(screen.queryByTestId('journal-template-open')).toBeNull();
});

it('saves the entries shown, oldest first, as a dossier and as an index', async () => {
  await notebook();
  await fireEvent.click(await screen.findByRole('button', { name: '#gel 2' }));
  await fireEvent.click(screen.getByTestId('journal-export-md'));
  await waitFor(() => {
    expect(saved).toHaveLength(1);
  });
  const dossier = (await saved[0]?.blob.text()) ?? '';
  expect(saved[0]?.name).toMatch(/^Bench log - \d{4}-\d\d-\d\d\.md$/);
  expect(dossier).toContain('- Filters: #gel\n- Entries: 2');
  expect(dossier.indexOf('· Gel run](#entry-1)')).toBeGreaterThan(0);
  expect(dossier.indexOf('· Primer order](#entry-2)')).toBeGreaterThan(0);
  expect(dossier).toContain('- [[Protocol A]]: [1](#entry-1)');

  await fireEvent.click(screen.getByTestId('journal-export-csv'));
  await waitFor(() => {
    expect(saved).toHaveLength(2);
  });
  const rows = ((await saved[1]?.blob.text()) ?? '').trimEnd().split('\r\n');
  expect(rows[0]).toBe(
    '"Entry ID","Date","Title","Sealed revisions","Tags","References","Updated"',
  );
  expect(rows[1]).toMatch(/"Gel run",0,"pcr; gel","Protocol A",/);
  expect(rows).toHaveLength(3);
});

it('saves nothing when a text cannot be read, or once the journal is left', async () => {
  const { reads, workspace, store } = await notebook();
  await screen.findByRole('button', { name: '#gel 2' });
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  reads.mockRejectedValueOnce(new BackendError(503));
  await fireEvent.click(screen.getByTestId('journal-export-md'));
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('load', expect.any(BackendError));
  });

  const leave = workspace.activateContainer(store);
  await fireEvent.click(screen.getByTestId('journal-export-md'));
  leave();
  await waitFor(() => {
    expect(screen.getByTestId('journal-export-md')).toBeEnabled();
  });
  expect(saved).toEqual([]);
});

it('saves nothing while what an entry links to has no answer', async () => {
  const { store, workspace } = await notebook([PRIMER], (_, { workspace: { backend } }) => {
    vi.spyOn(backend.references, 'resolve').mockRejectedValue(new BackendError(503));
  });
  const [linked] = store.entries;
  await store.createEntry({
    body: {
      type: 'doc',
      content: [
        { type: 'paragraph', content: [{ type: 'reference', attrs: { id: linked?.id ?? '' } }] },
      ],
    },
  });
  const report = vi.spyOn(workspace, 'report').mockReturnValue(undefined);
  await fireEvent.click(screen.getByTestId('journal-export-csv'));
  await waitFor(() => {
    expect(report).toHaveBeenCalledWith('load', expect.any(Error));
  });
  expect(saved).toEqual([]);
});
