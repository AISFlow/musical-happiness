/**
 * "Similar papers in library" (SimilarPapers.svelte): the papers likest the one open,
 * each opening as a search hit does; a line while the library is still indexed; nothing
 * where the organization makes no vectors; an asking that failed said, and asked again on
 * "Try again"; and the asking of a paper no longer open is stopped, its late answer never
 * shown.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PaperDetailPanel from '$lib/features/library/PaperDetailPanel.svelte';
import SimilarPapers from '$lib/features/library/SimilarPapers.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  LibraryApi,
  PaperSearchHit,
  SimilarPapers as Similar,
} from '$lib/state/library-types.ts';
import { LibraryStore, type SelectedPaperRef } from '$lib/state/library.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
});

function hit(title: string, davNodeId: string): PaperSearchHit {
  return {
    davNodeId,
    visibility: 'workspace',
    title,
    authors: [{ family: 'Lovelace', given: 'Ada' }],
    year: 2024,
    pageNumber: 3,
    snippet: '',
    highlights: [],
    score: 0.9,
    canOpenFile: true,
  };
}

/** An asking the test answers, with the signal it was asked with. */
interface Asked {
  query: { davNodeId?: string | undefined; itemKey?: string | undefined };
  signal: AbortSignal | undefined;
  answer: (found: Similar) => void;
  fail: () => void;
}

function storeAsked(asked: Asked[]): LibraryStore {
  const api = {
    similarPapers: (_workspaceId: string, query: Asked['query'], signal?: AbortSignal) =>
      new Promise<Similar>((resolve, reject) => {
        const fail = () => {
          reject(new Error('503'));
        };
        asked.push({ query, signal, answer: resolve, fail });
      }),
  } as unknown as LibraryApi;
  return new LibraryStore('w', () => Promise.resolve(api));
}

const file = (davNodeId: string): SelectedPaperRef => ({ kind: 'file', davNodeId, title: 'open' });

async function settled(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

describe('SimilarPapers', () => {
  it('lists the likest papers, each opening as a hit does', async () => {
    const asked: Asked[] = [];
    const store = storeAsked(asked);
    const opened = vi.spyOn(store, 'selectHit').mockResolvedValue();
    render(SimilarPapers, { store, paper: file('f1') });
    await settled();
    expect(asked[0]?.query).toEqual({ davNodeId: 'f1' });
    asked[0]?.answer({ hits: [hit('Folding', 'f2'), hit('Proteins', 'f3')], vectors: 'on' });
    await settled();

    expect(screen.getByText(m.library_similar_title())).toBeTruthy();
    const items = screen.getAllByTestId('library-similar-item');
    expect(items.map((item) => item.textContent.includes('Lovelace'))).toEqual([true, true]);
    await fireEvent.click(screen.getByText('Proteins'));
    expect(opened).toHaveBeenCalledWith(expect.objectContaining({ davNodeId: 'f3' }));
  });

  it('says the library is indexed or the asking failed, and nothing where vectors are off', async () => {
    const asked: Asked[] = [];
    const store = storeAsked(asked);
    const { rerender } = render(SimilarPapers, { store, paper: file('f1') });
    await settled();
    asked[0]?.answer({ hits: [], vectors: 'indexing' });
    await settled();
    expect(screen.getByText(m.library_similar_indexing())).toBeTruthy();

    await rerender({ store, paper: file('f2') });
    await settled();
    asked[1]?.answer({ hits: [], vectors: 'vectors_off' });
    await settled();
    expect(screen.queryByTestId('library-similar-section')).toBeNull();

    await rerender({ store, paper: file('f3') });
    await settled();
    asked[2]?.fail();
    await settled();
    expect(screen.getByRole('alert')).toHaveTextContent(m.app_problem_load());
    await fireEvent.click(screen.getByRole('button', { name: m.app_retry() }));
    expect(asked[3]?.query).toEqual({ davNodeId: 'f3' });
    asked[3]?.answer({ hits: [hit('Again', 'f4')], vectors: 'on' });
    await settled();
    expect([screen.queryByRole('alert'), screen.getByText('Again')]).toEqual([
      null,
      expect.anything(),
    ]);
  });

  it('stops asking of a paper no longer open, and never shows its late answer', async () => {
    const asked: Asked[] = [];
    const store = storeAsked(asked);
    const { rerender } = render(SimilarPapers, { store, paper: file('f1') });
    await settled();
    await rerender({ store, paper: file('f2') });
    await settled();
    const [early, late] = asked;
    expect(early?.signal?.aborted).toBe(true);
    expect(late?.signal?.aborted).toBe(false);

    late?.answer({ hits: [hit('Later', 'f9')], vectors: 'on' });
    await settled();
    early?.answer({ hits: [hit('Earlier', 'f8')], vectors: 'on' });
    await settled();
    expect(screen.getByText('Later')).toBeTruthy();
    expect(screen.queryByText('Earlier')).toBeNull();
  });

  it('omits the subtitle span when a hit has no authors, year, or pageNumber', async () => {
    const asked: Asked[] = [];
    const store = storeAsked(asked);
    render(SimilarPapers, { store, paper: file('f1') });
    await settled();
    asked[0]?.answer({
      hits: [
        {
          davNodeId: 'f4',
          visibility: 'workspace',
          title: 'Minimal Paper',
          snippet: '',
          highlights: [],
          score: 0.8,
          canOpenFile: true,
        },
      ],
      vectors: 'on',
    });
    await settled();
    const button = screen.getByTestId('library-similar-item');
    expect(button.querySelectorAll('span')).toHaveLength(1);
  });

  it('loads similar papers when an item is opened without davNodeId until detail resolves it', async () => {
    const asked: Asked[] = [];
    const store = storeAsked(asked);
    store.selected = {
      kind: 'item',
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'CITE0001',
    };
    store.detailStatus = 'ready';
    store.detail = {
      item: {
        ownerId: 'u1',
        libraryId: 'users/1',
        itemKey: 'CITE0001',
        visibility: 'workspace',
        title: 'Cited Paper',
        davNodeId: 'f-cited',
        isOwner: true,
        canOpenFile: true,
        pageCount: 1,
        ingestStatus: 'done',
        backlinkCount: 0,
        createdAt: 0,
        updatedAt: 0,
      },
      backlinks: [],
    };
    const workspace = {
      info: { id: 'w', name: 'Lab', orgKind: 'shared' },
      containers: [],
    } as unknown as Workspace;
    render(PaperDetailPanel, {
      workspace,
      store,
      onOpenBacklink: vi.fn(),
    });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(asked).toHaveLength(1);
    expect(asked[0]?.query).toEqual({
      ownerId: 'u1',
      libraryId: 'users/1',
      itemKey: 'CITE0001',
    });
  });
});
