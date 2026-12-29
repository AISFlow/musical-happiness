/**
 * The journal as a research notebook, on its screen over the memory backend: the timeline
 * narrowed by what its entries name, and entries started from a template.
 */
import { fireEvent, screen, waitFor } from '@testing-library/svelte';
import { expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import { JournalBodies, TEXTS_AT_ONCE } from '$lib/features/journal/journal-bodies.svelte.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

import { text } from '../../state/support.ts';

import { day, deferred, GEL, notebook, PRIMER } from './support.ts';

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

it('finds a tag on an entry and one its text only writes alike, and lets go of one of two', async () => {
  // The oldest is not loaded, and has the tag on it: the server alone would answer with that one.
  const older = Array.from({ length: 50 }, (_, at) => ({ recordedAt: day(1) - at - 1 }));
  const oldest = { title: 'Ladder', recordedAt: day(1) - 99, tags: ['gel'] };
  const both = { title: 'Cloning', recordedAt: day(3), tags: ['gel', 'orders'] };
  const { api, store } = await notebook([GEL, PRIMER, both, ...older, oldest]);
  const list = vi.spyOn(api, 'listEntries');
  await fireEvent.click(await screen.findByRole('button', { name: '#gel 3' }));
  expect(titles()).toEqual(['Cloning', 'Primer order', 'Gel run']);
  await fireEvent.click(chip('#orders 2'));
  expect(titles()).toEqual(['Cloning', 'Primer order']);
  await fireEvent.click(chip('#gel 2'));
  expect(titles()).toEqual(['Cloning', 'Primer order']);
  // The connection comes back, and all is read anew: the chips still say what is shown.
  await store.reloadEntries();
  expect(chip('#orders 2')).toHaveAttribute('aria-pressed', 'true');
  expect(titles()).toEqual(['Cloning', 'Primer order']);
  expect(list.mock.calls.every(([, query]) => query?.tag === undefined)).toBe(true);
});

it('reads a few texts at a time, past one that fails, and that one again when asked', async () => {
  const drafts = Array.from({ length: 12 }, (_, at) => ({ title: `${at}`, body: text('#gel') }));
  let [open, most] = [0, 0];
  const down = new Set<string>();
  await notebook(drafts, (api, { entries }) => {
    down.add(entries[1]?.id ?? '');
    const read = api.getEntry.bind(api);
    vi.spyOn(api, 'getEntry').mockImplementation(async (journalId, entryId) => {
      most = Math.max(most, (open += 1));
      await Promise.resolve();
      open -= 1;
      if (down.has(entryId)) throw new BackendError(503);
      return read(journalId, entryId);
    });
  });
  await fireEvent.click(await screen.findByRole('button', { name: '#gel 11' }));
  // What is left out for want of its text would be missing in the file too.
  expect(screen.getByTestId('journal-export-md')).toBeDisabled();
  down.clear();
  await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
  await screen.findByRole('button', { name: '#gel 12' });
  expect(most).toBe(TEXTS_AT_ONCE);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.getByTestId('journal-export-md')).toBeEnabled();
});

it('misses the text of the open entry like any other, and asks for it again', async () => {
  let isOver = true;
  const report = vi.fn();
  await notebook([GEL, PRIMER], (api, store) => {
    vi.spyOn(store.workspace, 'report').mockImplementation(report);
    const gel = store.entries[1]?.id;
    const read = api.getEntry.bind(api);
    vi.spyOn(api, 'getEntry').mockImplementation((journalId, entryId) =>
      entryId === gel && isOver ? Promise.reject(new BackendError(401)) : read(journalId, entryId),
    );
    store.showEntry(gel);
  });
  await fireEvent.click(await screen.findByRole('button', { name: '#gel 1' }));
  expect(screen.getByRole('alert')).toHaveTextContent(/^Some entries couldn't be read/);
  expect(screen.getByTestId('journal-export-md')).toBeDisabled();
  // That the session is over is told by the reading of the texts too, not by the open entry alone.
  expect(report).toHaveBeenCalledTimes(2);
  isOver = false;
  await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
  await screen.findByRole('button', { name: '#gel 2' });
  expect(titles()).toEqual(['Primer order', 'Gel run']);
  expect(screen.getByTestId('journal-export-md')).toBeEnabled();
});

it('waits for the title of what a text links to, and asks for it again', async () => {
  let answer = deferred();
  const { reads, store } = await notebook([PRIMER], (_, { workspace: { backend } }) => {
    const resolve = backend.references.resolve.bind(backend.references);
    vi.spyOn(backend.references, 'resolve').mockImplementation(async (...asked) => {
      await answer.promise;
      return resolve(...asked);
    });
  });
  const node = { type: 'reference', attrs: { id: store.entries[0]?.id ?? '' } };
  const linking = { type: 'doc', content: [{ type: 'paragraph', content: [node] }] };
  await store.createEntry({ title: 'By title', body: text('[[Primer order]]') });
  await store.createEntry({ title: 'By link', body: linking });
  await fireEvent.click(await screen.findByRole('button', { name: 'Primer order 1' }));
  await waitFor(() => {
    expect(reads.mock.calls.length).toBeGreaterThanOrEqual(3);
  });
  await new Promise((resolve) => setTimeout(resolve, 50));
  // Every text is here, and the entry that links to it would still be missing in the file.
  expect(screen.getByTestId('journal-filter-count')).toHaveTextContent(/Reading entries/);
  expect(screen.getByTestId('journal-export-md')).toBeDisabled();
  answer.reject(new BackendError(503));
  const again = await screen.findByRole('button', { name: 'Try again' });
  expect(screen.getByTestId('journal-filter-count')).not.toHaveTextContent(/Reading entries/);
  expect(screen.getByTestId('journal-export-md')).toBeDisabled();
  answer = deferred();
  answer.resolve(undefined);
  await fireEvent.click(again);
  await screen.findByRole('button', { name: 'Primer order 2' });
  expect(titles().toSorted()).toEqual(['By link', 'By title']);
  expect(screen.getByTestId('journal-export-md')).toBeEnabled();
});

it('asks for no more texts when it is shown again while some are on their way', async () => {
  const drafts = Array.from({ length: 8 }, () => ({ body: text('#gel') }));
  const answer = deferred();
  let asked = 0;
  const { store } = await notebook(drafts, (api) => {
    const read = api.getEntry.bind(api);
    vi.spyOn(api, 'getEntry').mockImplementation(async (journalId, entryId) => {
      asked += 1;
      await answer.promise;
      return read(journalId, entryId);
    });
  });
  await waitFor(() => {
    expect(asked).toBe(TEXTS_AT_ONCE);
  });
  asked = 0;
  const bodies = new JournalBodies(store);
  bodies.follow()();
  bodies.follow();
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(asked).toBe(TEXTS_AT_ONCE);
  await fireEvent.click(screen.getByTestId('journal-filter-sealed'));
  expect(screen.getByTestId('journal-filter-count')).toHaveTextContent(/Shown: 0 of 8.*Reading/);
  answer.resolve(undefined);
  await waitFor(() => {
    expect(bodies.isDone).toBe(true);
  });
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
