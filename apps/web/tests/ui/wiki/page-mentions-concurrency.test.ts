/**
 * A mention is linked as it was shown (features/wiki/page-mentions.svelte.ts): where
 * somebody else writes in the text between the look at it and the link, their words are
 * kept, and the mention is found again among them or nothing is written.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import { PageMentions } from '$lib/features/wiki/page-mentions.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/backend.ts';

import { setup, text } from '../../state/support.ts';

const words = (value: string): DocNode => ({ type: 'text', text: value });
const paragraph = (...content: DocNode[]): DocNode => ({ type: 'paragraph', content });
const doc = (...content: DocNode[]): DocNode => ({ type: 'doc', content });
const lines = (...each: string[]): DocNode => doc(...each.map((line) => paragraph(words(line))));

const opened: PageMentions[] = [];

afterEach(() => {
  for (const mentions of opened.splice(0)) mentions.close();
  vi.restoreAllMocks();
});

/** The mentions of the page "Plan" listed and read, with the page "Log" that says `body`. */
async function listed(body: DocNode) {
  const { workspace, backend, world } = setup();
  await workspace.load();
  const wiki = await backend.wiki.createWiki(world.workspace.id, {
    title: 'Handbook',
    visibility: 'open',
  });
  const page = await backend.wiki.createPage(wiki.id, { title: 'Plan' });
  const log = await backend.wiki.createPage(wiki.id, { title: 'Log' });
  /** Somebody else writes the text whole, as it is then. */
  const patch = backend.wiki.patchPage.bind(backend.wiki);
  const writes = async (written: DocNode) => {
    const { updatedAt } = await backend.wiki.page(wiki.id, log.id);
    await patch(wiki.id, log.id, { body: written, readAt: updatedAt });
  };
  await writes(body);
  const mentions = new PageMentions(workspace, { wikiId: wiki.id, pageId: page.id }, 'Plan');
  opened.push(mentions);
  await mentions.toggle();
  await vi.waitFor(() => {
    expect(mentions.texts.of(log.id)).toBeDefined();
  });
  const mention = mentions.found?.find((each) => each.sourceId === log.id);
  if (!mention) throw new Error('the text is not listed');
  const told = () => {
    const now = mentions.texts.of(log.id);
    if (now === undefined || now === 'failed') return now;
    return now.contexts.map(({ before, matched, after }) => before + matched + after);
  };
  return {
    backend,
    mentions,
    link: (which: number | 'all') => mentions.link(mention, which),
    writes,
    patch,
    told,
    reference: { type: 'reference', attrs: { id: page.id } } satisfies DocNode,
    bodyOf: async () => (await backend.wiki.page(wiki.id, log.id)).body,
  };
}

describe('a mention in a page somebody else writes in', () => {
  it('is linked where the text is the one that was shown', async () => {
    const { link, mentions, bodyOf, reference } = await listed(lines('The Plan is late'));
    expect((await link(0))?.linked).toBe(1);
    expect(mentions.problem).toBe('');
    expect(await bodyOf()).toEqual(doc(paragraph(words('The '), reference, words(' is late'))));
  });

  it('is found again after others were written before it, and their words are kept', async () => {
    const { link, writes, bodyOf, reference } = await listed(lines('The Plan is late'));
    await writes(lines('A Plan of my own', 'No name here', 'The Plan is late'));
    expect((await link(0))?.linked).toBe(1);
    expect(await bodyOf()).toEqual(
      doc(
        paragraph(words('A Plan of my own')),
        paragraph(words('No name here')),
        paragraph(words('The '), reference, words(' is late')),
      ),
    );
  });

  it('is not linked where its own words were changed: it is shown anew, then linked', async () => {
    const { backend, link, mentions, writes, told, bodyOf, reference } = await listed(
      lines('The Plan is late'),
    );
    const theirs = lines('The Plan is on time');
    await writes(theirs);
    const patched = vi.spyOn(backend.wiki, 'patchPage');
    expect(await link(0)).toBeUndefined();
    expect(patched).not.toHaveBeenCalled();
    expect(await bodyOf()).toEqual(theirs);
    expect(mentions.problem).toBe(m.wiki_mention_conflict());
    expect(mentions.said).toBe('');
    expect(told()).toEqual(['The Plan is on time']);
    expect(mentions.found).toHaveLength(1);

    expect((await link(0))?.linked).toBe(1);
    expect(mentions.problem).toBe('');
    expect(await bodyOf()).toEqual(doc(paragraph(words('The '), reference, words(' is on time'))));
  });

  it('is not linked where its words are changed as it is being written', async () => {
    const { backend, link, mentions, writes, bodyOf } = await listed(
      lines('The Plan is late', 'Another Plan'),
    );
    const theirs = lines('Nothing of it', 'Another Plan');
    const patched = vi.spyOn(backend.wiki, 'patchPage').mockImplementationOnce(async () => {
      await writes(theirs);
      throw new BackendError(409);
    });
    expect(await link(0)).toBeUndefined();
    // By its place alone it would now be the other paragraph's.
    expect(patched).toHaveBeenCalledTimes(1);
    expect(await bodyOf()).toEqual(theirs);
    expect(mentions.problem).toBe(m.wiki_mention_conflict());
  });

  it('is known among others in the same words only while there are as many of them', async () => {
    const same = 'See the Plan';
    const { link, writes, bodyOf, reference } = await listed(lines(same, same));
    await writes(lines('New', same, same));
    expect((await link(1))?.linked).toBe(1);
    const linked = doc(
      paragraph(words('New')),
      paragraph(words(same)),
      paragraph(words('See the '), reference),
    );
    expect(await bodyOf()).toEqual(linked);

    const fewer = await listed(lines(same, same));
    await fewer.writes(lines(same));
    expect(await fewer.link(1)).toBeUndefined();
    expect(await fewer.bodyOf()).toEqual(lines(same));
  });
});

describe('all mentions of a page somebody else writes in', () => {
  it('are linked where what is written since says the name nowhere', async () => {
    const { link, writes, bodyOf, reference } = await listed(lines('A Plan', 'The Plan'));
    await writes(lines('A Plan', 'Their words', 'The Plan'));
    expect((await link('all'))?.linked).toBe(2);
    expect(await bodyOf()).toEqual(
      doc(
        paragraph(words('A '), reference),
        paragraph(words('Their words')),
        paragraph(words('The '), reference),
      ),
    );
  });

  it.each([
    ['one was changed', lines('A Plan', 'The Plan, changed')],
    ['one was added that was not shown', lines('A Plan', 'The Plan', 'One more Plan')],
    ['one is gone', lines('A Plan')],
  ])('are not linked, none of them, where %s', async (_, theirs) => {
    const { link, mentions, writes, bodyOf } = await listed(lines('A Plan', 'The Plan'));
    await writes(theirs);
    expect(await link('all')).toBeUndefined();
    expect(await bodyOf()).toEqual(theirs);
    expect(mentions.problem).toBe(m.wiki_mention_conflict());
  });
});

describe('a mention in a card somebody else writes in', () => {
  /** The seed's card "Alpha" with this body, listed for the page called "Plan". */
  async function inCard(body: DocNode) {
    const { workspace, backend, world } = setup();
    await workspace.load();
    const wiki = await backend.wiki.createWiki(world.workspace.id, {
      title: 'Handbook',
      visibility: 'open',
    });
    const card = [...world.blocks.values()].find((block) => block.title === 'Alpha');
    if (!card) throw new Error('the seed has no card');
    card.body = body;
    const page = await backend.wiki.createPage(wiki.id, { title: 'Plan' });
    const mentions = new PageMentions(workspace, { wikiId: wiki.id, pageId: page.id }, 'Plan');
    opened.push(mentions);
    await mentions.toggle();
    await vi.waitFor(() => {
      expect(mentions.texts.of(card.id)).toBeDefined();
    });
    const mention = mentions.found?.find((each) => each.sourceId === card.id);
    if (!mention) throw new Error('the card is not listed');
    const asked = vi.spyOn(backend.knowledge, 'linkMention');
    return { card, mentions, asked, link: () => mentions.link(mention, 0) };
  }

  it('is linked by the server where the first is the one shown', async () => {
    const { card, link, asked } = await inCard(text('The Plan is late'));
    card.body = lines('The Plan is late', 'Another Plan');
    expect((await link())?.linked).toBe(1);
    expect(asked).toHaveBeenCalledTimes(1);
  });

  it('is not asked of the server where it would link another than the one shown', async () => {
    const { card, link, asked, mentions } = await inCard(text('The Plan is late'));
    card.body = lines('Another Plan', 'The Plan is late');
    expect(await link()).toBeUndefined();
    expect(asked).not.toHaveBeenCalled();
    expect(mentions.problem).toBe(m.wiki_mention_conflict());
  });
});
