/** A journal on its screen over the memory backend, and the files a press there saves. */
import { cleanup, render } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { afterEach, beforeEach, vi } from 'vitest';

import JournalScreen from '$lib/features/journal/JournalScreen.svelte';
import type { Journals, NewJournalEntryDraft } from '$lib/state/journal-types.ts';
import { JournalStore } from '$lib/state/journal.svelte.ts';

import { setup, text } from '../../state/support.ts';

export const saved: { name: string; blob: Blob }[] = [];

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

export const day = (date: number): number => Date.UTC(2026, 10, date, 3);
export const GEL: NewJournalEntryDraft = {
  title: 'Gel run',
  recordedAt: day(1),
  tags: ['pcr'],
  body: text('Bands at 300 bp #gel, as in [[Protocol A]]'),
};
export const PRIMER: NewJournalEntryDraft = {
  title: 'Primer order',
  recordedAt: day(2),
  tags: ['orders'],
  body: text('Two sets for the next #gel'),
};

/** A journal with `drafts` on its screen, as the page of the app that is open. */
export async function notebook(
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

/** An answer that comes when the test says so. */
export function deferred<T = undefined>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((res, rej) => {
    [resolve, reject] = [res, rej];
  });
  return { promise, resolve, reject };
}
