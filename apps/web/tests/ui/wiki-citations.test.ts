/**
 * Component tests for wiki page citations (`listBlockCitations`,
 * `createBlockCitation`, `deleteBlockCitation`) via `WikiCitationsButton`
 * and `CardCitationsDialog`.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import WikiCitationsButton from '../../src/app/WikiCitationsButton.svelte';
import type { LibraryApi, LibraryItemView, PaperCitationView } from '$lib/state/library-types.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { WikiStore } from '$lib/state/wiki.svelte.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const PAPER: LibraryItemView = {
  ownerId: 'owner-1',
  libraryId: 'users/1',
  itemKey: 'ITEM0001',
  visibility: 'workspace',
  isOwner: true,
  canOpenFile: false,
  title: 'Attention Is All You Need',
  authors: [{ family: 'Vaswani', given: 'Ashish' }],
  year: 2017,
  pageCount: 15,
  ingestStatus: 'done',
  backlinkCount: 0,
  createdAt: 1,
  updatedAt: 1,
};

function makeCitation(id: string, quote: string): PaperCitationView {
  return {
    id,
    cardId: null,
    containerId: 'wiki-1',
    blockId: 'page-1',
    targetKind: 'wiki_page',
    ownerId: PAPER.ownerId,
    libraryId: PAPER.libraryId,
    itemKey: PAPER.itemKey,
    davNodeId: null,
    title: PAPER.title ?? null,
    authors: PAPER.authors ?? null,
    year: PAPER.year ?? null,
    doi: null,
    venue: null,
    citekey: null,
    page: 4,
    quote,
    canOpenFile: false,
    createdAt: 100,
  };
}

async function setupWiki(api: Partial<LibraryApi>, canEdit = true) {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  Object.assign(made.backend, { library: () => Promise.resolve(api as unknown as LibraryApi) });
  const writeJoined = vi.fn(<T>(write: () => Promise<T>) => write());
  const wiki = {
    wikiId: 'wiki-1',
    canEdit,
    container: { id: 'wiki-1', workspaceId: shared.id, isTemplate: false },
    writeJoined,
  } as unknown as WikiStore;
  return { workspace: made.workspace, workspaceId: shared.id, wiki, writeJoined };
}

describe('wiki page citations', () => {
  it('lists, creates, and deletes citations on a wiki page', async () => {
    const listBlockCitations = vi
      .fn()
      .mockResolvedValue([makeCitation('cite-1', 'Existing wiki quote')]);
    const createBlockCitation = vi.fn().mockResolvedValue(makeCitation('cite-2', 'New wiki quote'));
    const deleteBlockCitation = vi.fn().mockResolvedValue(undefined);
    const listItems = vi.fn().mockResolvedValue({ items: [PAPER], total: 1 });

    const { workspace, workspaceId, wiki } = await setupWiki({
      listBlockCitations,
      createBlockCitation,
      deleteBlockCitation,
      listItems,
    });

    render(WikiCitationsButton, {
      props: { workspace, wiki, pageId: 'page-1' },
    });

    await fireEvent.click(screen.getByTestId('wiki-citations-open'));
    await screen.findByText('“Existing wiki quote”');
    expect(listBlockCitations).toHaveBeenCalledWith(
      workspaceId,
      'wiki-1',
      'page-1',
      expect.any(AbortSignal),
    );

    await fireEvent.input(screen.getByTestId('card-citation-page-input'), {
      target: { value: '4' },
    });
    await fireEvent.input(screen.getByTestId('card-citation-quote-input'), {
      target: { value: 'New wiki quote' },
    });
    await fireEvent.submit(screen.getByTestId('card-citation-add-form'));

    await screen.findByText('“New wiki quote”');
    expect(createBlockCitation).toHaveBeenCalledWith(workspaceId, 'wiki-1', 'page-1', {
      ownerId: PAPER.ownerId,
      libraryId: PAPER.libraryId,
      itemKey: PAPER.itemKey,
      page: 4,
      quote: 'New wiki quote',
    });

    const [firstDelete] = screen.getAllByTestId('card-citation-delete');
    if (!firstDelete) throw new Error('expected delete button');
    await fireEvent.click(firstDelete);
    await waitFor(() => {
      expect(deleteBlockCitation).toHaveBeenCalledWith(workspaceId, 'wiki-1', 'page-1', 'cite-1');
    });
    expect(screen.queryByText('“Existing wiki quote”')).toBeNull();
  });

  it('shows refusal keeping typed quote on failure and hides edit controls for read-only users', async () => {
    const createBlockCitation = vi
      .fn()
      .mockRejectedValue(new BackendError(403, { detail: 'read only' }));
    const { workspace, wiki } = await setupWiki({
      listBlockCitations: vi.fn().mockResolvedValue([]),
      createBlockCitation,
      listItems: vi.fn().mockResolvedValue({ items: [PAPER], total: 1 }),
    });

    render(WikiCitationsButton, {
      props: { workspace, wiki, pageId: 'page-1' },
    });

    await fireEvent.click(screen.getByTestId('wiki-citations-open'));
    const quoteInput = await screen.findByTestId<HTMLInputElement>('card-citation-quote-input');
    await fireEvent.input(quoteInput, { target: { value: 'Keep this quote' } });
    await fireEvent.submit(screen.getByTestId('card-citation-add-form'));

    await waitFor(() => {
      expect(screen.getByRole('alert')).toBeTruthy();
    });
    expect(quoteInput.value).toBe('Keep this quote');
    cleanup();

    const readOnly = await setupWiki(
      {
        listBlockCitations: vi.fn().mockResolvedValue([makeCitation('cite-1', 'Visible')]),
      },
      false,
    );
    render(WikiCitationsButton, {
      props: { workspace: readOnly.workspace, wiki: readOnly.wiki, pageId: 'page-1' },
    });
    await fireEvent.click(screen.getByTestId('wiki-citations-open'));
    await screen.findByText('“Visible”');
    expect(screen.queryByTestId('card-citation-add-form')).toBeNull();
    expect(screen.queryByTestId('card-citation-delete')).toBeNull();
  });

  it('auto-joins an unjoined open wiki via wiki.writeJoined before creating or deleting a citation', async () => {
    const events: string[] = [];
    let joined = false;
    const listBlockCitations = vi.fn().mockResolvedValue([]);
    const createBlockCitation = vi.fn(() => {
      events.push(`create:joined=${String(joined)}`);
      if (!joined) return Promise.reject(new BackendError(403, { detail: 'not a member yet' }));
      return Promise.resolve(makeCitation('cite-joined', 'Joined quote'));
    });
    const deleteBlockCitation = vi.fn(() => {
      events.push(`delete:joined=${String(joined)}`);
      return Promise.resolve();
    });
    const listItems = vi.fn().mockResolvedValue({ items: [PAPER], total: 1 });

    const { workspace, wiki } = await setupWiki({
      listBlockCitations,
      createBlockCitation,
      deleteBlockCitation,
      listItems,
    });
    wiki.writeJoined = async <T>(write: () => Promise<T>): Promise<T> => {
      if (!joined) {
        events.push('join');
        joined = true;
      }
      return write();
    };

    render(WikiCitationsButton, {
      props: { workspace, wiki, pageId: 'page-1' },
    });

    await fireEvent.click(screen.getByTestId('wiki-citations-open'));
    await screen.findByTestId('card-citation-add-form');
    await fireEvent.input(screen.getByTestId('card-citation-quote-input'), {
      target: { value: 'Joined quote' },
    });
    await fireEvent.submit(screen.getByTestId('card-citation-add-form'));

    await screen.findByText('“Joined quote”');
    const [del] = screen.getAllByTestId('card-citation-delete');
    if (!del) throw new Error('expected delete button');
    await fireEvent.click(del);
    await waitFor(() => {
      expect(deleteBlockCitation).toHaveBeenCalledTimes(1);
    });
    expect(events).toEqual(['join', 'create:joined=true', 'delete:joined=true']);
  });
});
