/**
 * Papers chosen in the library's list and compared: how many may be, the table with its
 * columns left out and turned, the files it is saved as, and annotations that cannot be read.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import LibraryScreen from '$lib/features/library/LibraryScreen.svelte';
import { saveBlob } from '$lib/save.ts';
import type * as Save from '$lib/save.ts';
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';

import { setup } from '../state/support.ts';

vi.mock('$lib/save.ts', async (original) => ({
  ...(await original<typeof Save>()),
  saveBlob: vi.fn(),
}));

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

type ListAnnotations = NonNullable<LibraryApi['listAnnotations']>;

const paper = (at: number) =>
  ({
    ownerId: 'o',
    libraryId: 'l',
    itemKey: `P${String(at)}`,
    title: at === 1 ? '=1+1' : `Paper ${String(at)}`,
    authors: [{ family: 'Kim', given: 'Minji' }],
    citekey: `kim${String(at)}`,
    year: 2020 + at,
    doi: `10.1/${String(at)}`,
    pageCount: 30,
    ingestStatus: 'done',
    backlinkCount: 0,
  }) as LibraryItemView;

async function opened(count: number, listAnnotations: ListAnnotations, role?: 'guest') {
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }));
  const { backend, workspace } = setup();
  const shared = (await backend.workspaces()).find((one) => one.kind !== 'personal');
  await workspace.load(shared?.id);
  if (role && workspace.info) workspace.info = { ...workspace.info, role };
  const items = Array.from({ length: count }, (_, at) => paper(at + 1));
  const listItems = () => Promise.resolve({ items, total: count });
  render(LibraryScreen, {
    workspace,
    workspaceId: shared?.id ?? '',
    loadApi: () => Promise.resolve({ listItems, listAnnotations } as unknown as LibraryApi),
    onOpenBacklink: vi.fn(),
  });
  return screen.findAllByTestId<HTMLInputElement>('library-compare-pick');
}

const marks: ListAnnotations = (_, query) =>
  Promise.resolve({
    annotations: ['o', 'someone else'].map((ownerId) => ({
      ownerId,
      text: `of ${query?.itemKey ?? ''} by ${ownerId}`,
      position: { pageIndex: 8 },
    })) as never,
    nextCursor: query?.after || query?.itemKey !== 'P2' ? null : 'next',
  });

const table = () => {
  const matrix = screen.getByTestId('library-compare-matrix');
  return within(matrix)
    .getAllByRole('row')
    .map((row) => [...row.querySelectorAll('th, td')].map((cell) => cell.textContent.trim()));
};
const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));

describe('the papers chosen', () => {
  it('are two at least and twelve at most, and all let go at once', async () => {
    const boxes = await opened(13, marks);
    expect(screen.queryByTestId('library-compare-bar')).toBeNull();
    for (const box of boxes.slice(0, 1)) await fireEvent.click(box);
    expect(screen.getByTestId('library-compare-open')).toBeDisabled();
    for (const box of boxes.slice(1, 12)) await fireEvent.click(box);
    expect(screen.getByTestId('library-compare-open')).toHaveTextContent('Compare selected (12)');
    expect(boxes.map((box) => box.disabled)).toEqual(boxes.map((_, at) => at === 12));
    await fireEvent.click(boxes[0] as HTMLElement);
    expect(boxes[12]?.disabled).toBe(false);
    await press('library-compare-clear');
    expect(screen.queryByTestId('library-compare-bar')).toBeNull();
    expect(boxes.some((box) => box.checked)).toBe(false);
    expect(screen.getByRole('heading', { level: 1 })).toHaveFocus();
  });
});

describe('the comparison', () => {
  async function compared(listAnnotations = marks, role?: 'guest'): Promise<void> {
    const boxes = await opened(3, listAnnotations, role);
    for (const box of boxes.slice(0, 2)) await fireEvent.click(box);
    await press('library-compare-open');
    await screen.findByTestId('library-compare-matrix');
    await waitFor(() => {
      expect(screen.getByTestId('library-compare-csv')).toBeEnabled();
    });
  }

  it('shows the marks of each paper by its own reader, and saves what is shown', async () => {
    await compared();
    expect(table()).toEqual([
      [
        ...['Citation key', 'Title', 'Authors', 'Year', 'Venue / Journal', 'Reading (by marks)'],
        ...['Highlights and notes', 'Top excerpts', 'Notes', 'DOI / URL'],
      ],
      [
        ...['kim1', '=1+1', 'Kim, Minji', '2021', '', 'Marked to p. 9 of 30', '1'],
        ...['of P1 by o (p. 9)', '', 'https://doi.org/10.1/1'],
      ],
      [
        ...['kim2', 'Paper 2', 'Kim, Minji', '2022', '', 'Marked to p. 9 of 30', '2'],
        ...['of P2 by o (p. 9)\nof P2 by o (p. 9)', '', 'https://doi.org/10.1/2'],
      ],
    ]);
    for (const column of ['authors', 'venue', 'marked', 'highlights', 'excerpts', 'notes', 'doi']) {
      await press(`library-compare-column-${column}`);
    }
    await press('library-compare-turn');
    expect(table()).toEqual([
      ['Citation key', 'kim1', 'kim2'],
      ['Title', '=1+1', 'Paper 2'],
      ['Year', '2021', '2022'],
    ]);
    await press('library-compare-csv');
    await press('library-compare-md');
    const saved = vi.mocked(saveBlob).mock.calls;
    expect(saved.map(([, name]) => name)).toEqual(['Paper comparison.csv', 'Paper comparison.md']);
    expect(await saved[0]?.[0].text()).toContain(`"Title","'=1+1","Paper 2"`);
    expect(await saved[1]?.[0].text()).toContain('| Citation key | kim1 | kim2 |');
  });

  it('tells which papers could not be read, and reads those alone again', async () => {
    const list = vi.fn(marks).mockRejectedValueOnce(new Error('down'));
    await compared(list);
    expect(screen.getByTestId('library-compare-failed')).toHaveTextContent('could not be read: 1');
    expect(table()[1]?.slice(5, 9)).toEqual(Array(4).fill('Not read'));
    list.mockClear();
    await press('library-compare-retry');
    await waitFor(() => {
      expect(table()[1]?.[6]).toBe('1');
    });
    const asked = () => list.mock.calls.map(([, query]) => query?.itemKey);
    expect(asked()).toEqual(['P1']);
    // Opened again, all of them: their readers may have marked more since.
    await fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('library-compare-matrix')).toBeNull();
    });
    await press('library-compare-open');
    await waitFor(() => {
      expect(asked()).toEqual(['P1', 'P1', 'P2', 'P2']);
    });
  });

  it('asks for no annotation for a guest, and has no column of them', async () => {
    const list = vi.fn(marks);
    await compared(list, 'guest');
    expect(list).not.toHaveBeenCalled();
    expect(table()[0]).toEqual([
      ...['Citation key', 'Title', 'Authors', 'Year', 'Venue / Journal', 'DOI / URL'],
    ]);
  });
});
