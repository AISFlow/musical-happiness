/**
 * "Similar papers in library" (SimilarPapers.svelte): the papers likest the one open,
 * each opening as a search hit does; a line while the library is still indexed; nothing
 * where the organization makes no vectors or the asking failed; and the asking of a paper
 * no longer open is stopped, its late answer never shown.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import SimilarPapers from '$lib/features/library/SimilarPapers.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  LibraryApi,
  PaperSearchHit,
  SimilarPapers as Similar,
} from '$lib/state/library-types.ts';
import { LibraryStore, type SelectedPaperRef } from '$lib/state/library.svelte.ts';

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

  it('says the library is indexed, and shows nothing where vectors are off or it failed', async () => {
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
    expect(screen.queryByTestId('library-similar-section')).toBeNull();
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
});
