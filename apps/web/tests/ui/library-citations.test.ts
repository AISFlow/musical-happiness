/**
 * Three fixes of the library's citations, each held here (25B R2 F10, P2-9): a card's
 * citations stay oldest first when one is added; the form that cites a paper on a card
 * is closed and emptied when another paper is selected, so that the quote of one is
 * never sent for another; a download's link is in the document when it is clicked, as
 * Firefox asks.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CardCitationsDialog from '$lib/features/library/CardCitationsDialog.svelte';
import PaperDetailPanel from '$lib/features/library/PaperDetailPanel.svelte';
import type { LibraryApi, LibraryItemView, PaperCitationView } from '$lib/state/library-types.ts';
import { LibraryStore, triggerBlobDownload } from '$lib/state/library.svelte.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

/** A workspace of the seed that is shared, opened. */
async function sharedWorkspace(): Promise<ReturnType<typeof setup>> {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  return made;
}

const paper: LibraryItemView = {
  ownerId: 'owner',
  libraryId: 'library',
  itemKey: 'PAPER234',
  visibility: 'workspace',
  isOwner: true,
  canOpenFile: false,
  title: 'A paper',
  pageCount: 0,
  ingestStatus: 'done',
  backlinkCount: 0,
  createdAt: 0,
  updatedAt: 0,
};

const citation = (id: string, quote: string, createdAt: number): PaperCitationView => ({
  id,
  cardId: 'card',
  containerId: 'board',
  blockId: 'card',
  targetKind: 'card',
  ownerId: paper.ownerId,
  libraryId: paper.libraryId,
  itemKey: paper.itemKey,
  davNodeId: null,
  title: paper.title ?? null,
  authors: null,
  year: null,
  doi: null,
  venue: null,
  citekey: null,
  page: null,
  quote,
  canOpenFile: false,
  createdAt,
});

describe('the citations of a card', () => {
  it('stay oldest first when one is added', async () => {
    const made = await sharedWorkspace();
    const api = {
      listCardCitations: () => Promise.resolve([citation('first', 'Written first', 1)]),
      listItems: () => Promise.resolve({ items: [paper], total: 1 }),
      createCardCitation: () => Promise.resolve(citation('second', 'Written second', 2)),
    };
    Object.assign(made.backend, { library: () => Promise.resolve(api as unknown as LibraryApi) });
    const workspaceId = made.workspace.info?.id ?? '';
    render(CardCitationsDialog, {
      props: { open: true, workspace: made.workspace, workspaceId, cardId: 'card', canEdit: true },
    });
    await screen.findByText('“Written first”');
    await fireEvent.submit(await screen.findByTestId('card-citation-add-form'));
    await screen.findByText('“Written second”');
    const quotes = screen
      .getAllByTestId('card-citation-item')
      .map((each) => (each.textContent.includes('Written first') ? 'first' : 'second'));
    expect(quotes).toEqual(['first', 'second']);
  });
});

describe('the form that cites a paper on a card', () => {
  it('is closed and emptied when another paper is selected', async () => {
    const made = await sharedWorkspace();
    const api = { cards: () => Promise.resolve([]) };
    const store = new LibraryStore(made.workspace.info?.id ?? '', () =>
      Promise.resolve(api as unknown as LibraryApi),
    );
    store.selected = { kind: 'file', davNodeId: 'first-file', title: 'First' };
    render(PaperDetailPanel, {
      props: { workspace: made.workspace, store, onOpenBacklink: vi.fn() },
    });
    await fireEvent.click(await screen.findByTestId('library-cite-toggle'));
    const quote = await screen.findByTestId<HTMLInputElement>('library-cite-quote');
    await fireEvent.input(quote, { target: { value: 'Of the first paper' } });

    store.selected = { kind: 'file', davNodeId: 'second-file', title: 'Second' };
    await tick();
    expect(screen.queryByTestId('library-cite-form')).toBeNull();
    await fireEvent.click(screen.getByTestId('library-cite-toggle'));
    await waitFor(() => {
      expect(screen.getByTestId<HTMLInputElement>('library-cite-quote').value).toBe('');
    });
    store.dispose();
  });
});

describe('a download of the library', () => {
  it('clicks a link that is in the document, and takes it away after', () => {
    vi.spyOn(URL, 'createObjectURL').mockReturnValue('blob:download');
    vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => undefined);
    const clicked: { connected: boolean; name: string }[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      clicked.push({ connected: this.isConnected, name: this.download });
    });
    triggerBlobDownload(new Blob(['@misc{a}']), 'references.bib');
    expect(clicked).toEqual([{ connected: true, name: 'references.bib' }]);
    expect(document.querySelector('a[download]')).toBeNull();
  });
});
