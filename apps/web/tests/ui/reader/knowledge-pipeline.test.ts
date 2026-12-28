/**
 * What a reader makes of an article on its screen: its highlights and the list narrowed, and
 * the highlights saved as a file.
 */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { ReaderApi, ReaderItem } from '$lib/state/reader-types.ts';

import { HIGHLIGHTS, openArticle, press, second } from './article-fixtures.ts';
import { item, showReader } from './reader-fixtures.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

const shown = () => screen.queryAllByTestId('reader-highlight').map((one) => one.dataset.color);

const search = (value: string) =>
  fireEvent.input(screen.getByTestId('reader-filter-words'), { target: { value } });

describe('the highlights of an article', () => {
  it('are narrowed by colour and words, and still lead to their place', async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    const { rerender } = await openArticle();
    expect(screen.queryByTestId('reader-filter-green')).toBeNull();
    await press('reader-filter-blue');
    expect(shown()).toEqual(['blue']);
    await fireEvent.click(screen.getByRole('button', { name: 'Second there.' }));
    expect(scrolled.mock.contexts).toEqual([document.getElementById('hl-h2')]);
    await search('WHY');
    expect(screen.getByTestId('reader-filter-none')).toBeInTheDocument();
    expect(screen.queryByTestId('reader-copy-highlights')).toBeNull();
    await press('reader-filter-all');
    expect(shown()).toEqual(['yellow']);
    // The one highlight the words match goes: the other is hidden by them, and they can be cleared.
    await rerender([second]);
    expect(shown()).toEqual([]);
    await search('');
    expect(shown()).toEqual(['blue']);
  });

  it('are given up a colour with its last one, which narrows nothing once it is marked again', async () => {
    const { rerender } = await openArticle();
    await press('reader-filter-blue');
    await rerender(HIGHLIGHTS.slice(0, 1));
    expect(shown()).toEqual(['yellow']);
    await rerender(HIGHLIGHTS);
    expect(shown()).toEqual(['yellow', 'blue']);
  });

  it('are saved as a Markdown file, those shown alone', async () => {
    let file: Blob | undefined;
    vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
      if (blob instanceof Blob) file = blob;
      return 'blob:digest';
    });
    const names: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    await openArticle();
    await press('reader-filter-blue');
    await press('reader-download-highlights');
    expect(names).toEqual(['title-a-highlights.md']);
    const text = await file?.text();
    expect(text).toContain('> Second there.');
    expect(text).not.toContain('First here.');
  });
});

describe('a highlight changed while others are narrowed', () => {
  const note = () => screen.getByTestId('reader-highlight-edit-note');
  /** The first of the two, its note changed and not yet sent. */
  async function editing() {
    const made = await openArticle();
    const [first] = screen.getAllByTestId('reader-highlight-edit-open');
    if (first) await fireEvent.click(first);
    await fireEvent.input(note(), { target: { value: 'typed' } });
    return made;
  }
  const submit = () => fireEvent.submit(screen.getByTestId('reader-highlight-edit'));

  it('stays with what is typed of it, and is in no file or page of those shown', async () => {
    const { patchHighlight } = await editing();
    await search('second');
    expect(shown()).toEqual(['yellow', 'blue']);
    expect(note()).toHaveValue('typed');
    await search('no such words');
    expect(shown()).toEqual(['yellow']);
    // It is there to be changed alone: narrowed, there is nothing to copy.
    expect(screen.queryByTestId('reader-copy-highlights')).toBeNull();
    await submit();
    expect(patchHighlight.mock.calls[0]?.[2]).toEqual({ note: 'typed' });
  });

  it('gives the focus to the search once its change takes it out of view', async () => {
    const { store, rerender } = await editing();
    await search('why first');
    await submit();
    await rerender(store.open?.highlights ?? []);
    await waitFor(() => {
      expect(screen.getByTestId('reader-filter-words')).toHaveFocus();
    });
    expect(screen.queryByTestId('reader-highlight-edit')).toBeNull();
    expect(shown()).toEqual([]);
  });
});

describe('the list of articles', () => {
  it('is narrowed as words are typed, and the keys go through what is shown', async () => {
    const pages: ReaderItem[][] = [
      [item('a', { highlightCount: 1 }), item('b'), item('c', { author: 'Kim' })],
      [item('d'), item('e', { highlightCount: 1 })],
    ];
    const items = vi.fn((_ws: string, { cursor }: { cursor?: string }) =>
      Promise.resolve({ items: pages[cursor ? 1 : 0], nextCursor: cursor ? null : 'next' }),
    );
    const api = {
      feeds: () => Promise.reject(new Error('none')),
      items,
      item: (_ws: string, id: string) =>
        Promise.resolve({ item: item(id), contentMarkdown: 'Body.', highlights: [] }),
    } as unknown as ReaderApi;
    const { onOpen } = await showReader(api, 'a');
    const cards = () => screen.queryAllByTestId('reader-card').map((card) => card.textContent);
    const words = screen.getByTestId('reader-search');
    await fireEvent.input(words, { target: { value: 'kim' } });
    expect(cards()).toEqual([expect.stringContaining('Title c')]);
    expect(items).toHaveBeenCalledOnce();
    await fireEvent.input(words, { target: { value: '' } });
    await press('reader-with-highlights');
    expect(cards()).toHaveLength(1);
    // None after it on this page: the next one is read, and gone through as it is shown.
    await fireEvent.keyDown(document.body, { key: 'j', code: 'KeyJ' });
    await waitFor(() => {
      expect(onOpen.mock.calls).toEqual([['e']]);
    });
  });
});
