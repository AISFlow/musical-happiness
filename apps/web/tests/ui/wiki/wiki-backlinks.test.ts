/**
 * What names a page, under it (features/wiki/WikiBacklinks.svelte), over the
 * backend in memory: the words around each reference and mention, the box
 * that narrows both, and the references put in the place of a mention.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import WikiBacklinks from '$lib/features/wiki/WikiBacklinks.svelte';
import { BackendError } from '$lib/state/backend.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import { setup, text } from '../../state/support.ts';

const reference = (id: string): DocNode => ({ type: 'reference', attrs: { id } });
const paragraph = (...content: DocNode[]): DocNode => ({ type: 'paragraph', content });
const doc = (...content: DocNode[]): DocNode => ({ type: 'doc', content });
const words = (value: string): DocNode => ({ type: 'text', text: value });
const code = (value: string): DocNode => ({ ...words(value), marks: [{ type: 'code' }] });

const stores: WikiStore[] = [];

afterEach(() => {
  cleanup();
  for (const store of stores.splice(0)) store.close();
  vi.restoreAllMocks();
});

/** A wiki with the page "Road plan" and a page for each of `bodies`, and what names the first shown. */
async function shown(bodies: Record<string, (target: string) => DocNode>) {
  const { workspace, backend, world } = setup();
  await workspace.load();
  const wiki = await backend.wiki.createWiki(world.workspace.id, {
    title: 'Handbook',
    visibility: 'open',
  });
  const target = await backend.wiki.createPage(wiki.id, { title: 'Road plan' });
  const ids: Record<string, string> = {};
  for (const [title, body] of Object.entries(bodies)) {
    const { id, updatedAt } = await backend.wiki.createPage(wiki.id, { title });
    await backend.wiki.patchPage(wiki.id, id, { body: body(target.id), readAt: updatedAt });
    ids[title] = id;
  }
  await workspace.load();
  const store = new WikiStore(workspace, wiki.id);
  stores.push(store);
  await store.load();
  render(WikiBacklinks, { props: { wiki: store, pageId: target.id } });
  const bodyOf = async (title: string) =>
    (await backend.wiki.page(wiki.id, ids[title] ?? '')).body?.content;
  return { backend, wiki, target, ids, bodyOf };
}

const openMentions = async (): Promise<HTMLElement> => {
  const section = await screen.findByTestId('unlinked-mentions');
  await fireEvent.click(within(section).getByRole('button', { name: /unlinked mentions/i }));
  return section;
};
const row = (id: string | undefined): HTMLElement | null =>
  document.querySelector(`[data-mention="${id ?? ''}"], [data-backlink="${id ?? ''}"]`);

describe('the backlinks of a page', () => {
  it('show the words around the reference, the name marked and nothing of it markup', async () => {
    const { ids } = await shown({
      Log: (id) => doc(paragraph(words('<b>See</b> '), reference(id), words(' for the dates'))),
    });
    const list = await screen.findByTestId('card-backlinks');
    const context = await within(list).findByTestId('mention-context');
    expect(context).toHaveTextContent('<b>See</b> Road plan for the dates');
    expect(context.querySelector('mark')).toHaveTextContent('Road plan');
    expect(context.querySelector('b')).toBeNull();
    expect(row(ids.Log)).not.toBeNull();
  });

  it('take no room while nothing names the page', async () => {
    await shown({ Log: () => text('Nothing') });
    await screen.findByTestId('unlinked-mentions');
    expect(screen.queryByTestId('card-backlinks')).toBeNull();
    expect(screen.queryByTestId('backlinks-filter')).toBeNull();
  });

  it('are narrowed by title and by the words around the name, and all back when it is emptied', async () => {
    const { ids } = await shown({
      Log: (id) => doc(paragraph(words('Asphalt for '), reference(id))),
      Budget: (id) => doc(paragraph(words('Money for '), reference(id))),
    });
    const box = await screen.findByTestId('backlinks-filter');
    await fireEvent.input(box, { target: { value: 'budg' } });
    await waitFor(() => {
      expect(row(ids.Log)).toBeNull();
    });
    expect(row(ids.Budget)?.querySelector('mark')).toHaveTextContent('Budg');
    expect(screen.getByTestId('backlinks-filter-count')).toHaveTextContent('1 / 2');

    await fireEvent.input(box, { target: { value: 'asphalt' } });
    await waitFor(() => {
      expect(row(ids.Log)).not.toBeNull();
    });
    expect(row(ids.Budget)).toBeNull();

    await fireEvent.input(box, { target: { value: 'zebra' } });
    await screen.findByText('Nothing matches.');
    await fireEvent.click(screen.getByTestId('backlinks-filter-clear'));
    expect(box).toHaveValue('');
    expect(box).toHaveFocus();
    expect(row(ids.Log)).not.toBeNull();
    expect(row(ids.Budget)).not.toBeNull();
  });
});

describe('the mentions of a page', () => {
  it('are linked one at a time, and the text is a backlink from the first on', async () => {
    const { ids, target, bodyOf } = await shown({
      Log: () => text('The road plan slipped, and the Road plan is late'),
    });
    const section = await openMentions();
    await waitFor(() => {
      expect(within(section).getByTestId('mention-link-all')).toHaveTextContent('Link all 2');
    });
    await fireEvent.click(within(section).getByRole('button', { name: 'Link in Log' }));
    await waitFor(async () => {
      expect(await bodyOf('Log')).toEqual([
        paragraph(
          words('The '),
          reference(target.id),
          words(' slipped, and the Road plan is late'),
        ),
      ]);
    });
    // One is left: the text stays in the list with it, with nothing to link all of.
    await waitFor(() => {
      expect(within(section).queryByTestId('mention-link-all')).toBeNull();
    });
    expect(row(ids.Log)).not.toBeNull();
    await fireEvent.click(within(section).getByRole('button', { name: 'Link in Log' }));
    await waitFor(() => {
      expect(section.querySelector('[data-mention]')).toBeNull();
    });
    const backlinks = await screen.findByTestId('card-backlinks');
    expect(backlinks.querySelectorAll('[data-backlink]')).toHaveLength(1);
    expect(screen.getByTestId('mentions-said')).toHaveTextContent('Linked in Log: 1');
  });

  it('are linked all at once, but for code and a part of a longer name', async () => {
    const block: DocNode = { type: 'codeBlock', content: [words('road plan')] };
    const { target, bodyOf } = await shown({
      Log: () =>
        doc(
          paragraph(words('Road plan, road plan_v2, '), code('road plan'), words(' road plan')),
          block,
        ),
    });
    const section = await openMentions();
    await fireEvent.click(
      await within(section).findByRole('button', { name: 'Link all 2 in Log' }),
    );
    await waitFor(async () => {
      const [first, second] = (await bodyOf('Log')) ?? [];
      expect(first).toEqual(
        paragraph(
          reference(target.id),
          words(', road plan_v2, '),
          code('road plan'),
          words(' '),
          reference(target.id),
        ),
      );
      expect(second?.content).toEqual(block.content);
    });
    await waitFor(() => {
      expect(section.querySelector('[data-mention]')).toBeNull();
    });
  });

  it('that are only a part of a longer name have no button, and say why', async () => {
    const { ids } = await shown({ Log: () => text('See road plan_v2') });
    const section = await openMentions();
    await within(section).findByTestId('mention-kept');
    const mention = row(ids.Log);
    expect(mention && within(mention).queryByRole('button')).toBeNull();
  });

  it('are linked in the text as it is now, read again when it was changed meanwhile', async () => {
    const { backend, wiki, ids, target, bodyOf } = await shown({
      Log: () => text('The road plan'),
    });
    const section = await openMentions();
    const patch = backend.wiki.patchPage.bind(backend.wiki);
    let changed = false;
    vi.spyOn(backend.wiki, 'patchPage').mockImplementation(async (wikiId, pageId, change) => {
      if (!changed) {
        changed = true;
        const { updatedAt } = await backend.wiki.page(wiki.id, pageId);
        await patch(wiki.id, pageId, { body: text('Now the road plan is new'), readAt: updatedAt });
        throw new BackendError(409);
      }
      return patch(wikiId, pageId, change);
    });
    await fireEvent.click(await within(section).findByRole('button', { name: 'Link in Log' }));
    await waitFor(async () => {
      expect(await bodyOf('Log')).toEqual([
        paragraph(words('Now the '), reference(target.id), words(' is new')),
      ]);
    });
    expect(row(ids.Log)).not.toBeNull();
  });

  it('that are gone since say so, and nothing is written', async () => {
    const { backend, wiki, ids } = await shown({ Log: () => text('The road plan') });
    const section = await openMentions();
    const button = await within(section).findByRole('button', { name: 'Link in Log' });
    const { updatedAt } = await backend.wiki.page(wiki.id, ids.Log ?? '');
    await backend.wiki.patchPage(wiki.id, ids.Log ?? '', { body: text('Gone'), readAt: updatedAt });
    const patched = vi.spyOn(backend.wiki, 'patchPage');
    await fireEvent.click(button);
    expect(await within(section).findByRole('alert')).toHaveTextContent(/text has changed/);
    expect(patched).not.toHaveBeenCalled();
  });

  it('are narrowed with the backlinks, by the words around the name', async () => {
    const { ids } = await shown({
      Log: () => text('The road plan slipped'),
      Budget: () => text('Money of the road plan'),
    });
    await openMentions();
    const box = await screen.findByTestId('backlinks-filter');
    await fireEvent.input(box, { target: { value: 'SLIPPED' } });
    await waitFor(() => {
      expect(row(ids.Budget)).toBeNull();
    });
    expect(row(ids.Log)).not.toBeNull();
    await fireEvent.keyDown(box, { key: 'Escape' });
    expect(row(ids.Budget)).not.toBeNull();
  });
});

it('a mention in a card is linked by the server, the first alone', async () => {
  const { workspace, backend, world } = setup();
  await workspace.load();
  const wiki = await backend.wiki.createWiki(world.workspace.id, {
    title: 'Handbook',
    visibility: 'open',
  });
  // The seed's card "Alpha" says "first body".
  const target = await backend.wiki.createPage(wiki.id, { title: 'first body' });
  await workspace.load();
  const store = new WikiStore(workspace, wiki.id);
  stores.push(store);
  await store.load();
  const linked = vi.spyOn(backend.knowledge, 'linkMention');
  render(WikiBacklinks, { props: { wiki: store, pageId: target.id } });
  const section = await openMentions();
  await fireEvent.click(await within(section).findByRole('button', { name: 'Link in Alpha' }));
  await screen.findByTestId('card-backlinks');
  expect(linked).toHaveBeenCalledTimes(1);
  expect(within(section).queryByTestId('mention-link-all')).toBeNull();
});
