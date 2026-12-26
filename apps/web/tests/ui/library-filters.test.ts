/**
 * The list of the library's screen as the reader chooses it (`LibraryFilterBar`,
 * `LibraryPapers`): filters and orders over the whole library, whose rest is read when one
 * is chosen, and the export of what is listed. And a paper's citation, copied in three
 * forms (`PaperCitationActions`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { LazyChunk } from '$lib/chunk-reload.svelte.ts';
import LibraryScreen from '$lib/features/library/LibraryScreen.svelte';
import PaperCitationActions from '$lib/features/library/PaperCitationActions.svelte';
import PaperDetailPanel from '$lib/features/library/PaperDetailPanel.svelte';
import type { LibraryAnnotation, LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import { LibraryStore } from '$lib/state/library.svelte.ts';

import { setup } from '../state/support.ts';

beforeEach(() => {
  vi.stubGlobal(
    'matchMedia',
    vi.fn((query: string) => ({
      matches: true,
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const paper = (at: number, over: Partial<LibraryItemView> = {}): LibraryItemView => ({
  ownerId: 'owner',
  libraryId: 'library',
  itemKey: `PAPER${String(at)}`,
  visibility: 'workspace',
  isOwner: true,
  canOpenFile: false,
  title: `Paper ${String(at)}`,
  authors: [{ family: 'Kim', given: 'Minji' }],
  citekey: `kim${String(at)}`,
  pageCount: 0,
  ingestStatus: 'none',
  backlinkCount: 0,
  createdAt: 1000 - at,
  updatedAt: 0,
  ...over,
});

const annotation = (itemKey: string): Partial<LibraryAnnotation> => ({
  ownerId: 'owner',
  libraryId: 'library',
  itemKey,
});

type ListItems = LibraryApi['listItems'];
type ListAnnotations = NonNullable<LibraryApi['listAnnotations']>;

/** The library's screen over `papers`, which the server gives as it is asked: at most 200 at a time. */
async function opened(papers: LibraryItemView[], role?: 'guest') {
  const made = setup();
  const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
  if (!shared) throw new Error('no shared workspace');
  await made.workspace.load(shared.id);
  if (role && made.workspace.info) made.workspace.info = { ...made.workspace.info, role };
  const listItems = vi.fn<ListItems>((_, query = {}) => {
    const from = query.offset ?? 0;
    const items = papers.slice(from, from + Math.min(query.limit ?? 100, 200));
    return Promise.resolve({ items, total: papers.length });
  });
  const listAnnotations = vi.fn<ListAnnotations>();
  render(LibraryScreen, {
    workspace: made.workspace,
    workspaceId: shared.id,
    loadApi: () => Promise.resolve({ listItems, listAnnotations } as unknown as LibraryApi),
    onOpenBacklink: vi.fn(),
  });
  await screen.findByTestId('library-items-list');
  return { listItems, listAnnotations, workspaceId: shared.id };
}

const titles = () =>
  screen
    .queryAllByTestId('library-item-row')
    .map((row) => row.querySelector('span')?.textContent.trim());

const choose = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

/** The files the page has saved since: their names, and the last one's text. */
function savedFiles() {
  let last: Blob | undefined;
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    if (blob instanceof Blob) last = blob;
    return 'blob:library';
  });
  const names: string[] = [];
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    names.push(this.download);
  });
  return { names, text: async () => (await last?.text()) ?? '' };
}

describe('the list of the library', () => {
  const few = [
    paper(1, { year: 2024, title: 'Zeta', backlinkCount: 1 }),
    paper(2, { year: 2026, title: 'Alpha', davNodeId: 'file', pieceKind: 'page' }),
    paper(3, { year: 2025, title: 'Mu', backlinkCount: 3, davNodeId: 'f3', pieceKind: 'page' }),
  ];

  it('is narrowed by filters that add up, and all of it comes back at once', async () => {
    const { listItems } = await opened(few);
    expect(titles()).toEqual(['Zeta', 'Alpha', 'Mu']);
    expect(screen.getByTestId('library-filter-all')).toHaveAttribute('aria-pressed', 'true');

    await fireEvent.click(screen.getByTestId('library-filter-cited'));
    expect(titles()).toEqual(['Zeta', 'Mu']);
    await fireEvent.click(screen.getByTestId('library-filter-pdf'));
    expect(titles()).toEqual(['Mu']);
    expect(screen.getByTestId('library-shown-count')).toHaveTextContent('1 of 3 papers');
    await choose('library-filter-year', '2024');
    expect(screen.getByTestId('library-filter-empty')).toBeVisible();
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();

    await fireEvent.click(screen.getByTestId('library-filter-all'));
    expect(titles()).toHaveLength(3);
    expect(screen.getByTestId('library-filter-cited')).toHaveAttribute('aria-pressed', 'false');
    expect(screen.getByTestId<HTMLSelectElement>('library-filter-year').value).toBe('');
    // A library read whole at first is not read again.
    expect(listItems).toHaveBeenCalledTimes(1);
  });

  it('is ordered by year or title, and offers no year where all are of one', async () => {
    await opened(few);
    await choose('library-sort', 'year');
    expect(titles()).toEqual(['Alpha', 'Mu', 'Zeta']);
    await choose('library-sort', 'title');
    expect(titles()).toEqual(['Alpha', 'Mu', 'Zeta']);
    await choose('library-sort', 'added');
    expect(titles()).toEqual(['Zeta', 'Alpha', 'Mu']);
    cleanup();
    await opened([paper(1, { year: 2024 }), paper(2, { year: 2024 })]);
    expect(screen.queryByTestId('library-filter-year')).toBeNull();
    cleanup();
    await opened([paper(1, { year: 2024 }), paper(2)]);
    await choose('library-filter-year', '2024');
    expect(titles()).toEqual(['Paper 1']);
  });

  it('reads the rest of a large library once a filter or an order asks for all of it', async () => {
    const many = Array.from({ length: 450 }, (_, at) => paper(at, { year: 1500 + at }));
    const { listItems, workspaceId } = await opened(many);
    expect(titles()).toHaveLength(100);
    expect(listItems).toHaveBeenCalledTimes(1);

    await choose('library-sort', 'year');
    await waitFor(() => {
      expect(titles()[0]).toBe('Paper 449');
    });
    expect(listItems.mock.calls.slice(1).map(([, query]) => query)).toEqual([
      { scope: 'all', limit: 200, offset: 0 },
      { scope: 'all', limit: 200, offset: 199 },
      { scope: 'all', limit: 200, offset: 398 },
    ]);
    expect(listItems.mock.calls[1]?.[0]).toBe(workspaceId);
    expect(screen.getByTestId('library-shown-count')).toHaveTextContent('450 of 450 papers');
    expect(titles()).toHaveLength(100);
    await fireEvent.click(screen.getByTestId('library-show-more'));
    expect(titles()).toHaveLength(200);
  });

  /** The server's order is by the last change: the first paper it gives here was added first. */
  const changedOnly = (length: number) =>
    Array.from({ length }, (_, at) => paper(at, { createdAt: at, year: at < 100 ? 2020 : 1987 }));

  it('goes on past the first hundred in the same order, and is by date added only when asked', async () => {
    const { listItems } = await opened(changedOnly(130));
    const first = titles();
    expect(first[0]).toBe('Paper 0');
    expect(screen.getByTestId('library-shown-count')).toHaveTextContent('130 of 130 papers');
    await fireEvent.click(screen.getByTestId('library-show-more'));
    await waitFor(() => {
      expect(titles()).toHaveLength(130);
    });
    expect(titles().slice(0, 100)).toEqual(first);
    await choose('library-sort', 'added');
    expect(titles()[0]).toBe('Paper 129');
    expect(listItems).toHaveBeenCalledTimes(2);
  });

  it('offers the years of papers not read yet once the years are looked at', async () => {
    await opened(changedOnly(130));
    const years = () =>
      [...screen.getByTestId<HTMLSelectElement>('library-filter-year').options].map(
        ({ value }) => value,
      );
    expect(years()).toEqual(['', '2020']);
    await fireEvent.focus(screen.getByTestId('library-filter-year'));
    await waitFor(() => {
      expect(years()).toEqual(['', '2020', '1987']);
    });
  });

  it('says that not all was read when the rest fails, and reads it again when asked', async () => {
    const { listItems } = await opened(
      Array.from({ length: 150 }, (_, at) => paper(at, { backlinkCount: at === 140 ? 1 : 0 })),
    );
    listItems.mockRejectedValueOnce(new Error('offline'));
    await fireEvent.click(screen.getByTestId('library-filter-cited'));
    await waitFor(() => {
      expect(screen.getByTestId('library-shown-count')).toHaveTextContent('Only 100 of 150');
    });
    expect(titles()).toEqual([]);
    await fireEvent.click(screen.getByTestId('library-filter-retry'));
    await waitFor(() => {
      expect(titles()).toEqual(['Paper 140']);
    });
    expect(screen.queryByTestId('library-filter-retry')).toBeNull();
  });

  it('reads the list again where it changed under the reading, and misses no paper', async () => {
    const saved = savedFiles();
    const papers = Array.from({ length: 230 }, (_, at) => paper(at));
    const { listItems } = await opened(papers);
    listItems.mockImplementationOnce(() => {
      const items = papers.slice(0, 200);
      // Someone changes the 211th paper: it is the first now, and the 199th begins the next page.
      papers.unshift(...papers.splice(210, 1));
      return Promise.resolve({ items, total: 230 });
    });
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('Exported 230 papers');
    });
    expect(await saved.text()).toContain('{kim210,');
    expect(listItems.mock.calls.map(([, query]) => query?.offset)).toEqual([
      undefined,
      0,
      199,
      0,
      199,
    ]);
  });

  it('counts and exports the papers there are now, not those there were when it was opened', async () => {
    const saved = savedFiles();
    const papers = Array.from({ length: 130 }, (_, at) => paper(at));
    await opened(papers);
    papers.splice(50, 1);
    papers.unshift(paper(500), paper(501));
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('Exported 131 papers');
    });
    expect(screen.getByTestId('library-shown-count')).toHaveTextContent('131 of 131 papers');
    const text = await saved.text();
    expect(text).toContain('{kim500,');
    expect(text).not.toContain('{kim50,');
  });

  it('says that not all was read of a list that never holds still', async () => {
    const { listItems } = await opened(Array.from({ length: 150 }, (_, at) => paper(at)));
    let turn = 0;
    listItems.mockImplementation(() => {
      turn += 1;
      return Promise.resolve({ items: [paper(1000 + turn)], total: 150 });
    });
    await choose('library-sort', 'title');
    await waitFor(() => {
      expect(screen.getByTestId('library-shown-count')).toHaveTextContent('Only 100 of 150');
    });
    expect(titles()).toHaveLength(100);
    expect(screen.getByTestId('library-filter-retry')).toBeVisible();
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();
  });

  it('drops what it reads of a list that was left for another', async () => {
    const { listItems } = await opened(Array.from({ length: 150 }, (_, at) => paper(at)));
    let signal: AbortSignal | undefined;
    listItems.mockImplementationOnce((_, __, given) => {
      signal = given;
      return new Promise(() => undefined);
    });
    await choose('library-sort', 'title');
    await waitFor(() => {
      expect(signal).toBeDefined();
    });
    await fireEvent.click(screen.getByTestId('library-scope-mine'));
    await waitFor(() => {
      expect(signal?.aborted).toBe(true);
      expect(listItems).toHaveBeenLastCalledWith(
        expect.any(String),
        { scope: 'mine', limit: 200, offset: 0 },
        expect.any(AbortSignal),
      );
    });
  });

  it('tells the papers with notes from all their annotations, page after page, and hides that from a guest', async () => {
    const { listAnnotations } = await opened(few);
    listAnnotations
      .mockResolvedValueOnce({
        annotations: [annotation('PAPER1'), annotation('GONE')] as LibraryAnnotation[],
        nextCursor: 'next',
      })
      .mockResolvedValueOnce({
        annotations: [annotation('PAPER3')] as LibraryAnnotation[],
        nextCursor: null,
      });
    expect(listAnnotations).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    await waitFor(() => {
      expect(titles()).toEqual(['Zeta', 'Mu']);
    });
    expect(listAnnotations.mock.calls.map(([, query]) => query)).toEqual([
      { limit: 200 },
      { limit: 200, after: 'next' },
    ]);
    // Off and on again: they are kept.
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    expect(titles()).toEqual(['Zeta', 'Mu']);
    expect(listAnnotations).toHaveBeenCalledTimes(2);
    cleanup();

    await opened(few, 'guest');
    expect(screen.queryByTestId('library-filter-notes')).toBeNull();
    expect(screen.getByTestId('library-filter-cited')).toBeVisible();
  });

  it('is exported as one BibTeX file of the papers listed, in their order', async () => {
    const saved = savedFiles();
    await opened(few);
    await fireEvent.click(screen.getByTestId('library-filter-cited'));
    await choose('library-sort', 'title');
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    const notice = screen.getByTestId('library-export-notice');
    await waitFor(() => {
      expect(notice).toHaveTextContent('Exported 2 papers to fvoci-library.bib.');
    });
    expect(saved.names).toEqual(['fvoci-library.bib']);
    expect((await saved.text()).match(/^@.*$/gm)).toEqual(['@misc{kim3,', '@misc{kim1,']);
    expect(notice).toHaveAttribute('role', 'status');
    await fireEvent.click(screen.getByTestId('library-filter-all'));
    expect(notice).toHaveTextContent('');
  });

  it('assigns filtered export keys across all workspace papers in both all and mine scopes', async () => {
    const saved = savedFiles();
    const shared = paper(1, {
      ownerId: 'other',
      visibility: 'workspace',
      isOwner: false,
      year: 2025,
      citekey: 'key',
      title: 'Shared 2025',
    });
    const personal = paper(2, {
      ownerId: 'owner',
      visibility: 'owner',
      isOwner: true,
      year: 2026,
      citekey: 'key',
      title: 'Personal 2026',
    });
    const allPapers = [shared, personal];
    const { listItems } = await opened(allPapers);
    listItems.mockImplementation((_, query = {}) => {
      const subset =
        query.scope === 'mine'
          ? allPapers.filter((item) => item.isOwner)
          : query.scope === 'shared'
            ? allPapers.filter((item) => item.visibility === 'workspace')
            : allPapers;
      const from = query.offset ?? 0;
      return Promise.resolve({
        items: subset.slice(from, from + Math.min(query.limit ?? 100, 200)),
        total: subset.length,
      });
    });

    await choose('library-filter-year', '2026');
    expect(titles()).toEqual(['Personal 2026']);
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('fvoci-library.bib');
    });
    expect((await saved.text()).match(/^@misc\{.*$/gm)).toEqual(['@misc{key-b,']);
    // Already in scope: 'all' with the whole list loaded — zero extra listItems calls.
    expect(listItems).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByTestId('library-filter-all'));
    await fireEvent.click(screen.getByTestId('library-scope-mine'));
    await waitFor(() => {
      expect(titles()).toEqual(['Personal 2026']);
    });
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('fvoci-library.bib');
    });
    expect(listItems).toHaveBeenLastCalledWith(
      expect.any(String),
      { scope: 'all', limit: 200, offset: 0 },
      expect.any(AbortSignal),
    );
    expect((await saved.text()).match(/^@misc\{.*$/gm)).toEqual(['@misc{key-b,']);
  });

  it('re-reads annotations when the store list reloads so newly noted papers appear', async () => {
    const items = [paper(1, { title: 'First' }), paper(2, { title: 'Second' })];
    const { listAnnotations } = await opened(items);
    listAnnotations
      .mockResolvedValueOnce({
        annotations: [annotation('PAPER1')] as LibraryAnnotation[],
        nextCursor: null,
      })
      .mockResolvedValueOnce({
        annotations: [annotation('PAPER1'), annotation('PAPER2')] as LibraryAnnotation[],
        nextCursor: null,
      });
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    await waitFor(() => {
      expect(titles()).toEqual(['First']);
    });
    expect(listAnnotations).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByTestId('library-scope-mine'));
    await waitFor(() => {
      expect(titles()).toEqual(['First', 'Second']);
    });
    expect(listAnnotations).toHaveBeenCalledTimes(2);
  });
});

describe('the export of a library not read to its end', () => {
  const many = Array.from({ length: 130 }, (_, at) => paper(at));

  it('is of all its papers: the rest is read first', async () => {
    const saved = savedFiles();
    const { listItems } = await opened(many);
    expect(listItems).toHaveBeenCalledTimes(1);
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('Exported 130 papers');
    });
    expect((await saved.text()).match(/^@/gm)).toHaveLength(130);
    expect(saved.names).toHaveLength(1);
  });

  it('is not made of a part of it when the rest cannot be read, and can be tried again', async () => {
    const saved = savedFiles();
    const { listItems } = await opened(many);
    listItems.mockRejectedValueOnce(new Error('offline'));
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    const retry = await screen.findByTestId('library-filter-retry');
    // Pressed again, it would save the hundred papers that were read as if they were all.
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();
    await fireEvent.click(retry);
    await waitFor(() => {
      expect(screen.queryByTestId('library-filter-retry')).toBeNull();
      expect(screen.getByTestId('library-export-filtered')).toBeEnabled();
    });
    expect(saved.names).toEqual([]);
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('Exported 130 papers');
    });
  });
});

describe('the bound of fifty requests', () => {
  /** Has the server give `size` papers of `papers` at a time, and calls `before` with each request's number. */
  const inPagesOf = (
    size: number,
    papers: LibraryItemView[],
    before?: (request: number) => void,
  ): ListItems => {
    let requests = 0;
    return (_, query = {}) => {
      requests += 1;
      before?.(requests);
      const from = query.offset ?? 0;
      return Promise.resolve({ items: papers.slice(from, from + size), total: papers.length });
    };
  };

  it('leaves a library past it without an export, and says how much of it was read', async () => {
    const saved = savedFiles();
    const papers = Array.from({ length: 130 }, (_, at) => paper(at));
    const { listItems } = await opened(papers);
    listItems.mockClear().mockImplementation(inPagesOf(3, papers));
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-shown-count')).toHaveTextContent(
        'Only 101 of 130 papers were read. Export is off',
      );
    });
    expect(listItems).toHaveBeenCalledTimes(50);
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();
    // Read again it would end at the same place.
    expect(screen.queryByTestId('library-filter-retry')).toBeNull();
    expect(screen.getByTestId('library-export-notice')).toHaveTextContent('');
    expect(saved.names).toEqual([]);
  });

  it('begins again with a list that is read again', async () => {
    const saved = savedFiles();
    const papers = Array.from({ length: 140 }, (_, at) => paper(at));
    const { listItems } = await opened(papers);
    listItems.mockClear().mockImplementation(
      inPagesOf(4, papers, (request) => {
        if (request === 40) papers.unshift(...papers.splice(135, 1));
      }),
    );
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(screen.getByTestId('library-export-notice')).toHaveTextContent('Exported 140 papers');
    });
    expect(listItems.mock.calls.length).toBeGreaterThan(50);
    expect((await saved.text()).match(/^@/gm)).toHaveLength(140);
  });

  it('leaves the papers with notes without an export too, where there are more notes', async () => {
    const { listAnnotations } = await opened([paper(1), paper(2)]);
    listAnnotations.mockResolvedValue({
      annotations: [annotation('PAPER1')] as LibraryAnnotation[],
      nextCursor: 'next',
    });
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    await waitFor(() => {
      expect(titles()).toEqual(['Paper 1']);
    });
    expect(listAnnotations).toHaveBeenCalledTimes(50);
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();
    expect(screen.queryByTestId('library-filter-retry')).toBeNull();
    // Of all papers, whatever notes they have, it can be made.
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    expect(screen.getByTestId('library-export-filtered')).toBeEnabled();
  });
});

describe('the export of the papers with notes', () => {
  /** An export of 130 papers under way, whose filter is changed to notes before the papers come. */
  async function changedToNotes(notes: Awaited<ReturnType<ListAnnotations>> | Error) {
    const saved = savedFiles();
    const papers = Array.from({ length: 130 }, (_, at) => paper(at));
    const { listItems, listAnnotations } = await opened(papers);
    if (notes instanceof Error) listAnnotations.mockRejectedValue(notes);
    else listAnnotations.mockResolvedValue(notes);
    let give = (): void => undefined;
    listItems.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          give = () => {
            resolve({ items: papers, total: 130 });
          };
        }),
    );
    await fireEvent.click(screen.getByTestId('library-export-filtered'));
    await waitFor(() => {
      expect(listItems).toHaveBeenCalledTimes(2);
    });
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();
    give();
    return saved;
  }

  it('waits for the notes where they are asked for while it is made', async () => {
    const saved = await changedToNotes({
      annotations: [annotation('PAPER120')] as LibraryAnnotation[],
      nextCursor: null,
    });
    await waitFor(() => {
      expect(saved.names).toHaveLength(1);
    });
    expect((await saved.text()).match(/^@.*$/gm)).toEqual(['@misc{kim120,']);
  });

  it('is not made without the notes where they cannot be read, nor of no papers', async () => {
    const unread = await changedToNotes(new Error('offline'));
    expect(await screen.findByTestId('library-filter-retry')).toBeVisible();
    await waitFor(() => {
      expect(screen.getByTestId('library-shown-count')).not.toHaveTextContent('Reading');
    });
    expect(unread.names).toEqual([]);
    cleanup();
    const none = await changedToNotes({ annotations: [], nextCursor: null });
    expect(await screen.findByTestId('library-filter-empty')).toBeVisible();
    await waitFor(() => {
      expect(screen.getByTestId('library-shown-count')).toHaveTextContent(/^0 of 130 papers$/);
    });
    expect(none.names).toEqual([]);
    expect(screen.getByTestId('library-export-notice')).toHaveTextContent('');
  });

  it('waits for all the notes, where reading them failed too', async () => {
    const { listAnnotations } = await opened([paper(1), paper(2)]);
    listAnnotations
      .mockResolvedValueOnce({
        annotations: [annotation('PAPER1')] as LibraryAnnotation[],
        nextCursor: 'next',
      })
      .mockRejectedValueOnce(new Error('offline'));
    await fireEvent.click(screen.getByTestId('library-filter-notes'));
    const retry = await screen.findByTestId('library-filter-retry');
    expect(titles()).toEqual(['Paper 1']);
    expect(screen.getByTestId('library-export-filtered')).toBeDisabled();

    listAnnotations.mockResolvedValueOnce({
      annotations: [annotation('PAPER1'), annotation('PAPER2')] as LibraryAnnotation[],
      nextCursor: null,
    });
    await fireEvent.click(retry);
    await waitFor(() => {
      expect(titles()).toEqual(['Paper 1', 'Paper 2']);
    });
    expect(screen.getByTestId('library-export-filtered')).toBeEnabled();
  });
});

describe('the citation of a paper', () => {
  const writeText = vi.fn<(text: string) => Promise<void>>();
  beforeEach(() => {
    writeText.mockReset().mockResolvedValue(undefined);
    vi.stubGlobal(
      'navigator',
      Object.assign(Object.create(navigator), { clipboard: { writeText } }),
    );
  });
  const cited = paper(1, {
    citekey: 'kim2026zeta',
    title: 'Zeta & co',
    year: 2026,
    venue: 'Notes',
  });

  it('is copied as BibTeX, as APA and as [@key], and each says that it was', async () => {
    render(PaperCitationActions, { paper: cited });
    for (const [testId, text] of [
      ['library-copy-citation', '[@kim2026zeta]'],
      ['library-copy-apa', 'Kim, M. (2026). Zeta & co. Notes.'],
      ['library-copy-bibtex', expect.stringContaining('  title = {Zeta \\& co},\n')],
    ] as const) {
      const button = screen.getByTestId(testId);
      await fireEvent.click(button);
      expect(writeText).toHaveBeenLastCalledWith(text);
      await waitFor(() => {
        expect(button).toHaveAttribute('data-copied');
      });
    }
    const said = screen.getAllByRole('status').map((each) => each.textContent);
    expect(said).toEqual(['Copied', 'Copied', 'Copied']);
    expect(screen.queryByTestId('library-citation-made')).toBeNull();
  });

  it('is shown to be selected where the browser copies nothing, until another paper is open', async () => {
    writeText.mockRejectedValue(new Error('refused'));
    const { rerender } = render(PaperCitationActions, { paper: cited });
    await fireEvent.click(screen.getByTestId('library-copy-apa'));
    const byHand = await screen.findByTestId<HTMLTextAreaElement>('library-copy-by-hand');
    expect(byHand.value).toBe('Kim, M. (2026). Zeta & co. Notes.');
    expect(screen.getByRole('alert')).toHaveTextContent('Could not copy');
    await rerender({ paper: paper(2) });
    expect(screen.queryByTestId('library-copy-by-hand')).toBeNull();
    expect(screen.getByRole('alert')).toHaveTextContent('');
  });

  it('is by a key made of the paper where it has none, which is said', () => {
    render(PaperCitationActions, { paper: { ...cited, citekey: null } });
    expect(screen.getByTestId('library-citation')).toHaveTextContent('[@kim2026zeta]');
    expect(screen.getByTestId('library-citation-made')).toBeVisible();
  });

  it('keeps the base citation visible and retryable when citation actions fail to load', async () => {
    const made = setup();
    const shared = (await made.backend.workspaces()).find((one) => one.kind !== 'personal');
    if (!shared) throw new Error('no shared workspace');
    await made.workspace.load(shared.id);
    const store = new LibraryStore(shared.id, () =>
      Promise.resolve({
        listAnnotations: () => Promise.resolve({ annotations: [], nextCursor: null }),
      } as unknown as LibraryApi),
    );
    store.selected = {
      kind: 'item',
      ownerId: cited.ownerId,
      libraryId: cited.libraryId,
      itemKey: cited.itemKey,
    };
    store.detail = { item: cited, backlinks: [] };
    store.detailStatus = 'ready';

    const loader = vi
      .fn<() => Promise<{ default: typeof PaperCitationActions }>>()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce({ default: PaperCitationActions });
    const citationChunk = new LazyChunk<typeof PaperCitationActions>(loader);

    try {
      render(PaperDetailPanel, {
        workspace: made.workspace,
        store,
        onOpenBacklink: vi.fn(),
        citationChunk,
      });
      const retry = await screen.findByTestId('library-citation-retry');
      expect(screen.getByTestId('library-citation')).toHaveTextContent('[@kim2026zeta]');
      expect(retry).toBeVisible();
      expect(loader).toHaveBeenCalledTimes(1);

      await fireEvent.click(retry);
      expect(await screen.findByTestId('library-copy-citation')).toBeVisible();
      expect(screen.queryByTestId('library-citation-retry')).toBeNull();
      expect(screen.getByTestId('library-citation')).toHaveTextContent('[@kim2026zeta]');
      expect(loader).toHaveBeenCalledTimes(2);
    } finally {
      store.dispose();
    }
  });
});
