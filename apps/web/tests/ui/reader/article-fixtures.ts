/** An article open in a workspace, for the tests of what a reader makes of it. */
import { fireEvent, render, screen } from '@testing-library/svelte';
import { vi } from 'vitest';

import ReaderArticle from '$lib/features/reader/ReaderArticle.svelte';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import type { ReaderApi, ReaderHighlight, ReaderHighlightCard } from '$lib/state/reader-types.ts';

import { item } from './reader-fixtures.ts';
import { setup } from '../../state/support.ts';

export const highlight = (id: string, quoteText: string, startOffset: number, change = {}) =>
  ({
    id,
    itemId: 'a',
    mine: true,
    quoteText,
    note: '',
    color: 'yellow',
    startOffset,
    fsrsCardId: null,
    ...change,
  }) as ReaderHighlight;
export const second = highlight('h2', 'Second there.', 12, { color: 'blue', endOffset: 25 });
export const HIGHLIGHTS = [
  highlight('h1', 'First here.', 0, { note: 'Why first?', endOffset: 11 }),
  second,
];

/** An article open in a workspace with a wiki, a journal and, in its list, a diary. */
export async function openArticle(highlights = HIGHLIGHTS) {
  const made = setup();
  const { backend, workspace, world } = made;
  const ws = world.workspace.id;
  const wiki = await backend.wiki.createWiki(ws, { title: 'Notes', visibility: 'open' });
  const journal = await (await backend.journals()).createJournal(ws, { title: 'Lab' });
  await workspace.load();
  const diary = { ...wiki, id: 'diary', kind: 'diary' as const, title: 'My diary' };
  workspace.containers = [diary, ...workspace.containers];
  // One the reader may write in: nothing but the rule keeps it from being offered.
  const permissionsOf = backend.myPermissions.bind(backend);
  vi.spyOn(backend, 'myPermissions').mockImplementation((id) =>
    permissionsOf(id === 'diary' ? wiki.id : id),
  );
  const patchHighlight = vi.fn<ReaderApi['patchHighlight']>((_ws, { highlightId }, change) =>
    Promise.resolve({ ...(highlights.find(({ id }) => id === highlightId) ?? second), ...change }),
  );
  /** The card of the reader's own highlight, which has it from then on. */
  const makeCard = vi.fn<ReaderApi['makeCard']>((_ws, { highlightId }) => {
    const of = highlights.find(({ id }) => id === highlightId) ?? second;
    const highlight = { ...of, fsrsCardId: `card-${highlightId}` };
    return Promise.resolve({ highlight, created: true } as ReaderHighlightCard);
  });
  const api = { makeCard, patchHighlight } as unknown as ReaderApi;
  const store = new ReaderStore(ws, () => Promise.resolve(api));
  const onNavigate = vi.fn();
  const detail = {
    item: item('a', { workspaceId: ws, excerpt: 'In short.' }),
    contentMarkdown: 'First here. Second there.',
    highlights,
  };
  store.open = detail;
  const show = () =>
    render(ReaderArticle, { store, detail, onBack: vi.fn(), workspace, onNavigate });
  const { rerender, unmount } = show();
  return {
    ...{ ...made, ws, wiki, journal, store, onNavigate, makeCard, patchHighlight, unmount },
    /** Shows the article anew, as once it was left for another. */
    show,
    /** Goes where the reader has another store, with no article open in it. */
    leaveReader: async () => {
      await rerender({ store: new ReaderStore(ws, () => Promise.resolve(api)) });
      unmount();
      store.dispose();
    },
    rerender: (left: ReaderHighlight[]) => rerender({ detail: { ...detail, highlights: left } }),
  };
}

export const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));
