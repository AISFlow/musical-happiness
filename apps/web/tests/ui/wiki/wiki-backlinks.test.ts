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
  const { unmount } = render(WikiBacklinks, { props: { wiki: store, pageId: target.id } });
  const bodyOf = async (title: string) =>
    (await backend.wiki.page(wiki.id, ids[title] ?? '')).body?.content;
  return { backend, wiki, target, ids, bodyOf, unmount };
}

const openMentions = async (): Promise<HTMLElement> => {
  const section = await screen.findByTestId('unlinked-mentions');
  await fireEvent.click(within(section).getByRole('button', { name: /unlinked mentions/i }));
  return section;
};
/** The button of a text, once what it links is shown. */
const linkButton = async (section: HTMLElement, name: string): Promise<HTMLElement> => {
  const button = await within(section).findByRole('button', { name });
  await waitFor(() => {
    expect(button).toHaveAttribute('aria-disabled', 'false');
  });
  return button;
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

  it('say of a text without the words that it shows the page whole, or could not be read', async () => {
    const { backend, wiki, target, unmount } = await shown({
      Log: (id) => doc({ type: 'transclusion', attrs: { id } }),
    });
    await screen.findByText('Shows this page in its body.');
    unmount();
    vi.spyOn(backend.wiki, 'page').mockRejectedValue(new BackendError(500));
    const store = stores[0];
    if (!store) throw new Error(`no store of ${wiki.id}`);
    render(WikiBacklinks, { props: { wiki: store, pageId: target.id } });
    await screen.findByText('Its text could not be loaded.');
  });

  it('say of a text whose comment alone names the page that it does', async () => {
    const { backend, wiki, target, ids, unmount } = await shown({ Log: () => text('Nothing') });
    unmount();
    const body = doc(paragraph(words('See '), reference(target.id)));
    await backend.wiki.createComment(wiki.id, ids.Log ?? '', body);
    const store = stores[0];
    if (!store) throw new Error(`no store of ${wiki.id}`);
    render(WikiBacklinks, { props: { wiki: store, pageId: target.id } });
    const list = await screen.findByTestId('card-backlinks');
    await within(list).findByText('Mentions this page in a comment.');
    expect(row(ids.Log)).not.toBeNull();
    expect(within(list).queryByTestId('mention-context')).toBeNull();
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
    await fireEvent.click(await linkButton(section, 'Link in Log'));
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
    await fireEvent.click(await linkButton(section, 'Link in Log'));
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

  it('are not linked before the text is read: until then its button does nothing', async () => {
    const { backend, bodyOf } = await shown({ Log: () => text('The road plan') });
    const read = backend.wiki.page.bind(backend.wiki);
    let come = (): void => undefined;
    const coming = new Promise<void>((resolve) => {
      come = resolve;
    });
    vi.spyOn(backend.wiki, 'page').mockImplementation(async (...of) => {
      await coming;
      return read(...of);
    });
    const patched = vi.spyOn(backend.wiki, 'patchPage');
    const section = await openMentions();
    const button = await within(section).findByRole('button', { name: 'Link in Log' });
    expect(button).toHaveAttribute('aria-disabled', 'true');
    await fireEvent.click(button);
    come();
    await fireEvent.click(await linkButton(section, 'Link in Log'));
    await waitFor(() => {
      expect(section.querySelector('[data-mention]')).toBeNull();
    });
    expect(patched).toHaveBeenCalledTimes(1);
    expect(await bodyOf('Log')).toHaveLength(1);
  });

  it('are linked in the text as it is now, read again when it was changed around them', async () => {
    const { backend, wiki, ids, target, bodyOf } = await shown({
      Log: () => text('The road plan'),
    });
    const section = await openMentions();
    await linkButton(section, 'Link in Log');
    const patch = backend.wiki.patchPage.bind(backend.wiki);
    const added = paragraph(words('Written by somebody else meanwhile'));
    let changed = false;
    vi.spyOn(backend.wiki, 'patchPage').mockImplementation(async (wikiId, pageId, change) => {
      if (!changed) {
        changed = true;
        const { body, updatedAt } = await backend.wiki.page(wiki.id, pageId);
        await patch(wiki.id, pageId, {
          body: doc(added, ...(body?.content ?? [])),
          readAt: updatedAt,
        });
        throw new BackendError(409);
      }
      return patch(wikiId, pageId, change);
    });
    await fireEvent.click(await linkButton(section, 'Link in Log'));
    await waitFor(async () => {
      expect(await bodyOf('Log')).toEqual([added, paragraph(words('The '), reference(target.id))]);
    });
    expect(row(ids.Log)).not.toBeNull();
  });

  it('that are gone since say so, and nothing is written', async () => {
    const { backend, wiki, ids } = await shown({ Log: () => text('The road plan') });
    const section = await openMentions();
    const button = await linkButton(section, 'Link in Log');
    const { updatedAt } = await backend.wiki.page(wiki.id, ids.Log ?? '');
    await backend.wiki.patchPage(wiki.id, ids.Log ?? '', { body: text('Gone'), readAt: updatedAt });
    const patched = vi.spyOn(backend.wiki, 'patchPage');
    await fireEvent.click(button);
    expect(await within(section).findByRole('alert')).toHaveTextContent(/text has changed/);
    expect(patched).not.toHaveBeenCalled();
  });

  it('are linked where the box found them, not where the text says it first', async () => {
    const { target, bodyOf } = await shown({
      Log: () =>
        doc(
          paragraph(words('The road plan is late')),
          paragraph(words('Money of the road plan slipped')),
        ),
      Budget: () => text('Money of the road plan'),
    });
    const section = await openMentions();
    await within(section).findByTestId('mention-link-all');
    await fireEvent.input(await screen.findByTestId('backlinks-filter'), {
      target: { value: 'slipped' },
    });
    await waitFor(() => {
      expect(within(section).getByTestId('mention-context')).toHaveTextContent(
        /^Money of the road plan slipped/,
      );
    });
    await fireEvent.click(await linkButton(section, 'Link in Log'));
    await waitFor(async () => {
      expect(await bodyOf('Log')).toEqual([
        paragraph(words('The road plan is late')),
        paragraph(words('Money of the '), reference(target.id), words(' slipped')),
      ]);
    });
  });

  it('are read no more once the page is left, though the list comes after', async () => {
    const { backend, unmount } = await shown({
      Log: () => text('The road plan'),
      Budget: () => text('Money of the road plan'),
    });
    const list = backend.knowledge.unlinkedMentions.bind(backend.knowledge);
    let come = (): void => undefined;
    const coming = new Promise<void>((resolve) => {
      come = resolve;
    });
    const asked = vi
      .spyOn(backend.knowledge, 'unlinkedMentions')
      .mockImplementation(async (...of) => {
        await coming;
        return list(...of);
      });
    await openMentions();
    expect(asked).toHaveBeenCalledTimes(1);
    unmount();
    const read = vi.spyOn(backend.wiki, 'page');
    come();
    expect(await asked.mock.results[0]?.value).toHaveLength(2);
    await new Promise((resolve) => setTimeout(resolve));
    expect(read).not.toHaveBeenCalled();
  });

  it('say so where the page lost the name meanwhile, and are listed anew', async () => {
    const { backend, wiki, target, ids, bodyOf } = await shown({
      Log: () => text('The scheme is late'),
      Budget: () => text('Money of the road plan'),
    });
    const call = (...aliases: string[]) =>
      backend.knowledge.putProperties(wiki.id, target.id, { aliases, tags: [], properties: [] });
    await call('Scheme');
    const section = await openMentions();
    const button = await linkButton(section, 'Link in Log');
    await call();
    const patched = vi.spyOn(backend.wiki, 'patchPage');
    await fireEvent.click(button);
    expect(await within(section).findByRole('alert')).toHaveTextContent(
      /no longer called “Scheme”/,
    );
    await waitFor(() => {
      expect(row(ids.Log)).toBeNull();
    });
    expect(patched).not.toHaveBeenCalled();
    expect(await bodyOf('Log')).toEqual([paragraph(words('The scheme is late'))]);
    // What is still said of it is linked as before.
    await fireEvent.click(await linkButton(section, 'Link in Budget'));
    await waitFor(() => {
      expect(row(ids.Budget)?.closest('[data-testid="card-backlinks"]')).not.toBeNull();
    });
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

/** The mentions of a page called as the seed's card "Alpha" says, with this body. */
async function mentionedInCard(body: DocNode) {
  const { workspace, backend, world } = setup();
  await workspace.load();
  const wiki = await backend.wiki.createWiki(world.workspace.id, {
    title: 'Handbook',
    visibility: 'open',
  });
  const card = [...world.blocks.values()].find((block) => block.title === 'Alpha');
  if (!card) throw new Error('the seed has no card');
  card.body = body;
  const target = await backend.wiki.createPage(wiki.id, { title: 'first body' });
  await workspace.load();
  const store = new WikiStore(workspace, wiki.id);
  stores.push(store);
  await store.load();
  const linked = vi.spyOn(backend.knowledge, 'linkMention');
  render(WikiBacklinks, { props: { wiki: store, pageId: target.id } });
  return { linked, section: await openMentions() };
}

it('a mention in a card is linked by the server, the first alone', async () => {
  const { linked, section } = await mentionedInCard(text('first body'));
  await fireEvent.click(await linkButton(section, 'Link in Alpha'));
  await screen.findByTestId('card-backlinks');
  expect(linked).toHaveBeenCalledTimes(1);
  expect(within(section).queryByTestId('mention-link-all')).toBeNull();
});

it('a card whose first mention is in the way shows that one, and has no button', async () => {
  const { section } = await mentionedInCard(text('first body_v2, not the first body'));
  await within(section).findByTestId('mention-kept');
  const context = within(section).getByTestId('mention-context');
  expect(context).toHaveTextContent('first body_v2, not the first body');
  expect(context.firstChild?.textContent).toBe('');
  expect(context.querySelector('mark')?.nextSibling?.textContent).toMatch(/^_v2/);
  expect(within(section).queryByRole('button', { name: 'Link in Alpha' })).toBeNull();
});
