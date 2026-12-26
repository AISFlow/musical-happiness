/**
 * The pages of a wiki looked through in its tree (`PageTree`, `TreeHead`), and
 * the pages around the one shown at its head (`PageNeighbors`).
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PageNeighbors from '$lib/features/wiki/PageNeighbors.svelte';
import PageTree from '$lib/features/wiki/PageTree.svelte';
import { COURSE_TREE_LABELS } from '$lib/features/wiki/tree-actions.ts';
import { TreeOpen } from '$lib/features/wiki/tree-open.svelte.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import { setup } from '../../state/support.ts';

const stores: WikiStore[] = [];

afterEach(() => {
  cleanup();
  for (const store of stores.splice(0)) store.close();
});

/** A wiki of these pages, each below the one its path names (`Travel/Trains`). */
async function wikiOf(...paths: string[]) {
  const { workspace, backend, world } = setup();
  await workspace.load();
  const wiki = await backend.wiki.createWiki(world.workspace.id, {
    title: 'Handbook',
    visibility: 'open',
  });
  const ids: Record<string, string> = {};
  for (const path of paths) {
    const names = path.split('/');
    const parentId = ids[names.slice(0, -1).join('/')] ?? '';
    const page = await backend.wiki.createPage(wiki.id, { title: names.at(-1) ?? '', parentId });
    ids[path] = page.id;
  }
  await workspace.load();
  const store = new WikiStore(workspace, wiki.id);
  stores.push(store);
  await store.load();
  return { store, ids };
}

const PAGES = ['Handbook', 'Travel', 'Travel/Trains', 'Minutes', 'Holidays'];

async function tree(change: Record<string, unknown> = {}, pages = PAGES) {
  const { store, ids } = await wikiOf(...pages);
  const props = {
    wiki: store,
    currentId: ids.Handbook,
    open: new TreeOpen('someone', store.wikiId),
    pageHref: (id: string) => `#${id}`,
    onOpenPage: vi.fn(),
    onCreate: vi.fn(),
    onMove: vi.fn(() => Promise.resolve(true)),
    ...change,
  };
  render(PageTree, { props });
  return { ...props, ids };
}
const titles = () => screen.queryAllByRole('treeitem').map((item) => item.ariaLabel);

describe('the box over the tree of a wiki', () => {
  it('leaves the pages found and those above them, counted, the words marked', async () => {
    const { open, ids } = await tree();
    expect(titles()).toEqual(['Handbook', 'Travel', 'Minutes', 'Holidays']);
    const box = screen.getByTestId('pages-filter');
    await fireEvent.input(box, { target: { value: 'TRAI' } });
    expect(titles()).toEqual(['Travel', 'Trains']);
    expect(screen.getByTestId('pages-filter-count')).toHaveTextContent('1 found');
    const found = screen.getByRole('treeitem', { name: 'Trains' });
    expect(found.querySelector('mark')).toHaveTextContent('Trai');
    // What the reader has unfolded is as it was.
    expect(open.has(ids.Travel ?? '')).toBe(false);

    await fireEvent.click(screen.getByTestId('pages-filter-clear'));
    expect(titles()).toEqual(['Handbook', 'Travel', 'Minutes', 'Holidays']);
    expect(box).toHaveFocus();
  });

  it('says when nothing is found, and Escape empties it', async () => {
    await tree();
    const box = screen.getByTestId('pages-filter');
    await fireEvent.input(box, { target: { value: 'zebra' } });
    expect(titles()).toEqual([]);
    expect(screen.getByText('Nothing matches.')).toBeInTheDocument();
    await fireEvent.keyDown(box, { key: 'Escape' });
    expect(titles()).toHaveLength(4);
  });

  it('leads on to the first page found, and a page made is shown in the whole tree', async () => {
    const { onCreate } = await tree();
    const box = screen.getByTestId('pages-filter');
    await fireEvent.input(box, { target: { value: 'trai' } });
    await fireEvent.keyDown(box, { key: 'Enter' });
    await waitFor(() => {
      expect(screen.getByRole('treeitem', { name: 'Trains' })).toHaveFocus();
    });
    await fireEvent.click(screen.getByTestId('new-page'));
    expect(onCreate).toHaveBeenCalledWith({});
    expect(box).toHaveValue('');
  });

  it('moves no page while the tree is narrowed', async () => {
    const { onMove } = await tree();
    const minutes = () => screen.getByRole('treeitem', { name: 'Minutes' });
    await fireEvent.input(screen.getByTestId('pages-filter'), { target: { value: 'min' } });
    await fireEvent.keyDown(minutes(), { key: 'ArrowUp', altKey: true });
    expect(onMove).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId('pages-filter-clear'));
    minutes().focus();
    await fireEvent.keyDown(minutes(), { key: 'ArrowUp', altKey: true });
    expect(onMove).toHaveBeenCalledTimes(1);
  });

  it('is not there over a few pages, nor in a course', async () => {
    await tree({}, PAGES.slice(0, 3));
    expect(screen.queryByTestId('pages-filter')).toBeNull();
    cleanup();
    await tree({ labels: COURSE_TREE_LABELS });
    expect(screen.queryByTestId('pages-filter')).toBeNull();
  });
});

describe('the pages around one', () => {
  async function around(path: string, pages = PAGES) {
    const { store, ids } = await wikiOf(...pages);
    const onOpenPage = vi.fn();
    render(PageNeighbors, {
      props: { wiki: store, pageId: ids[path] ?? '', pageHref: (id) => `#${id}`, onOpenPage },
    });
    return { ids, onOpenPage };
  }

  it('are the one before and the one after, and all of them in a menu', async () => {
    const { ids, onOpenPage } = await around('Travel');
    const previous = screen.getByRole('link', { name: 'Previous page: Handbook' });
    expect(previous).toHaveAttribute('href', `#${ids.Handbook ?? ''}`);
    await fireEvent.click(screen.getByRole('link', { name: 'Next page: Minutes' }));
    expect(onOpenPage).toHaveBeenLastCalledWith(ids.Minutes);
    // Opened elsewhere by the browser, not here.
    await fireEvent.click(previous, { ctrlKey: true });
    expect(onOpenPage).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('page-siblings')).toHaveTextContent('2 / 4');
    await fireEvent.click(screen.getByTestId('page-siblings'));
    await fireEvent.click(await screen.findByText('Holidays'));
    expect(onOpenPage).toHaveBeenLastCalledWith(ids.Holidays);
  });

  it('are those above it, each a link, for one with none beside it', async () => {
    const { ids, onOpenPage } = await around('Travel/Trains');
    const place = screen.getByTestId('page-neighbors');
    await fireEvent.click(within(place).getByRole('link', { name: 'Travel' }));
    expect(onOpenPage).toHaveBeenCalledWith(ids.Travel);
    expect(within(place).queryByTestId('page-siblings')).toBeNull();
  });

  it('are none for a page alone in its wiki', async () => {
    await around('Handbook', ['Handbook']);
    expect(screen.queryByTestId('page-neighbors')).toBeNull();
  });
});
