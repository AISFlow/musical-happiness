/**
 * The texts that say a page's name (features/wiki/source-texts.svelte.ts):
 * read a few at a time and for no list that is gone, and linked only where the
 * page is still called so and all that would be replaced is safe to replace.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import {
  linkInSource,
  SourceTexts,
  tellMentions,
  type LinkTarget,
  type MentionSource,
  type Source,
} from '$lib/features/wiki/source-texts.svelte.ts';
import { MENTIONS_MAX } from '$lib/logic/wiki-mentions.ts';
import { BackendError } from '$lib/state/backend.ts';

import { setup, text } from '../../state/support.ts';

afterEach(() => {
  vi.restoreAllMocks();
});

const THREAD = '01930000-0000-7000-8000-00000000c001';
const words = (value: string): DocNode => ({ type: 'text', text: value });
const commented = (value: string): DocNode => ({
  ...words(value),
  marks: [{ type: 'inlineComment', attrs: { threadId: THREAD } }],
});
const paragraph = (...content: DocNode[]): DocNode => ({ type: 'paragraph', content });
const doc = (...content: DocNode[]): DocNode => ({ type: 'doc', content });
const reference = (id: string): DocNode => ({ type: 'reference', attrs: { id } });

/** A wiki with the page "Roadmap", also called "Plan", and the page "Log" that says so. */
async function made(body: DocNode = text('The Plan is late')) {
  const { backend, world } = setup();
  const workspaceId = world.workspace.id;
  const wiki = await backend.wiki.createWiki(workspaceId, {
    title: 'Handbook',
    visibility: 'open',
  });
  const page = await backend.wiki.createPage(wiki.id, { title: 'Roadmap' });
  const target: LinkTarget = { wikiId: wiki.id, pageId: page.id };
  const call = (...aliases: string[]) =>
    backend.knowledge.putProperties(wiki.id, page.id, { aliases, tags: [], properties: [] });
  await call('Plan');
  const log = await backend.wiki.createPage(wiki.id, { title: 'Log' });
  await backend.wiki.patchPage(wiki.id, log.id, { body, readAt: log.updatedAt });
  const source: MentionSource = { id: log.id, kind: 'page', containerId: wiki.id, term: 'Plan' };
  /** Links in a text as it is told when that is asked. */
  const link = (which: number | 'all' = 'all', from = source) => {
    const told = tellMentions(world.blocks.get(from.id)?.body ?? null, from);
    return linkInSource(backend, workspaceId, target, from, { which, told });
  };
  const bodyOf = async () => (await backend.wiki.page(wiki.id, log.id)).body;
  return { backend, world, workspaceId, target, call, source, link, bodyOf };
}

/** Texts of which each is read when the test says so, by its place among those asked for. */
async function reading() {
  const { backend, source } = await made();
  const { body, ...page } = await backend.wiki.page(source.containerId, source.id);
  const asked: { id: string; answer: () => void; refuse: () => void }[] = [];
  vi.spyOn(backend.wiki, 'page').mockImplementation(
    (_wikiId, id) =>
      new Promise((resolve, reject) => {
        asked.push({
          id,
          answer: () => {
            resolve({ ...page, id, body });
          },
          refuse: () => {
            reject(new BackendError(500));
          },
        });
      }),
  );
  const texts = new SourceTexts<Source, string>(backend, (_body, { id }) => `read ${id}`);
  const want = (...ids: string[]) => {
    for (const id of ids) texts.want({ id, kind: 'page', containerId: source.containerId });
  };
  return { texts, want, asked, ids: () => asked.map(({ id }) => id) };
}

/** Lets what was answered be told. */
const settled = () => new Promise((resolve) => setTimeout(resolve));

describe('the texts of a list', () => {
  it('are read four at once, each once, the next when one is there', async () => {
    const { texts, want, asked, ids } = await reading();
    want('a', 'b', 'a', 'c', 'd', 'e', 'f', 'e');
    expect(ids()).toEqual(['a', 'b', 'c', 'd']);
    expect(texts.of('a')).toBeUndefined();
    asked[1]?.answer();
    await settled();
    expect(texts.of('b')).toBe('read b');
    expect(ids()).toEqual(['a', 'b', 'c', 'd', 'e']);
    for (const { answer } of asked) answer();
    await settled();
    expect(ids()).toEqual(['a', 'b', 'c', 'd', 'e', 'f']);
  });

  it('tell of one that could not be read, and go on with the others', async () => {
    const { texts, want, asked, ids } = await reading();
    want('a', 'b', 'c', 'd', 'e');
    asked[0]?.refuse();
    await settled();
    expect(texts.of('a')).toBe('failed');
    expect(ids()).toEqual(['a', 'b', 'c', 'd', 'e']);
  });

  it('keep what a text says since it was linked, whatever comes of the read before', async () => {
    const { texts, want, asked } = await reading();
    want('a', 'b');
    texts.hold({ id: 'a', kind: 'page', containerId: '' }, null);
    texts.hold({ id: 'b', kind: 'page', containerId: '' }, null);
    asked[0]?.refuse();
    asked[1]?.answer();
    await settled();
    expect([texts.of('a'), texts.of('b')]).toEqual(['read a', 'read b']);
  });

  it('are read no more once the list is closed, and those being read are not told', async () => {
    const { texts, want, asked, ids } = await reading();
    want('a', 'b', 'c', 'd', 'e', 'f');
    texts.close();
    asked[0]?.answer();
    asked[1]?.refuse();
    await settled();
    want('g');
    await settled();
    expect(ids()).toEqual(['a', 'b', 'c', 'd']);
    expect([texts.of('a'), texts.of('b')]).toEqual([undefined, undefined]);
  });
});

describe('a text that says the name', () => {
  it('is linked once it is no longer being changed', async () => {
    const { backend, target, link, bodyOf } = await made();
    const patch = backend.wiki.patchPage.bind(backend.wiki);
    const patched = vi.spyOn(backend.wiki, 'patchPage');
    patched.mockRejectedValueOnce(new BackendError(409));
    patched.mockRejectedValueOnce(new BackendError(409));
    patched.mockImplementation(patch);
    expect((await link()).linked).toBe(1);
    expect(patched).toHaveBeenCalledTimes(3);
    expect(await bodyOf()).toEqual(
      doc(paragraph(words('The '), reference(target.pageId), words(' is late'))),
    );
  });

  it('is held to what it said when it was told, whichever reading it is changed before', async () => {
    const { backend, source, link, bodyOf } = await made(text('The Plan is late'));
    const patch = backend.wiki.patchPage.bind(backend.wiki);
    const theirs = text('No Plan at all');
    const patched = vi.spyOn(backend.wiki, 'patchPage').mockImplementationOnce(async () => {
      const { updatedAt } = await backend.wiki.page(source.containerId, source.id);
      await patch(source.containerId, source.id, { body: theirs, readAt: updatedAt });
      throw new BackendError(409);
    });
    expect(await link(0)).toEqual({ linked: 0, body: theirs });
    expect(patched).toHaveBeenCalledTimes(1);
    expect(await bodyOf()).toEqual(theirs);
  });

  it('is given up after three writes it was changed before', async () => {
    const { backend, link } = await made();
    const patched = vi.spyOn(backend.wiki, 'patchPage').mockRejectedValue(new BackendError(409));
    await expect(link()).rejects.toMatchObject({ status: 409 });
    expect(patched).toHaveBeenCalledTimes(3);
  });

  it('is written no second time where the first was refused for another reason', async () => {
    const { backend, link } = await made();
    const patched = vi.spyOn(backend.wiki, 'patchPage').mockRejectedValue(new BackendError(403));
    await expect(link()).rejects.toMatchObject({ status: 403 });
    expect(patched).toHaveBeenCalledTimes(1);
  });

  it('is linked by another name of the page, whatever its case, and by its title', async () => {
    const { source, call, link } = await made(text('The PLAN, the roadmap'));
    await call('plan');
    expect((await link()).linked).toBe(1);
    expect((await link('all', { ...source, term: 'Roadmap' })).linked).toBe(1);
  });

  it('is left as it is where the page lost that name meanwhile, a page as a unit', async () => {
    const { backend, workspaceId, source, call, link, bodyOf } = await made();
    const course = await backend.course.createCourse(workspaceId, {
      title: 'Course',
      visibility: 'open',
    });
    const unit = await backend.course.createUnit(course.id, { title: 'Unit' });
    const body = text('The Plan again');
    await backend.course.patchUnit(course.id, unit.id, { body, readAt: unit.updatedAt });
    const patched = [
      vi.spyOn(backend.wiki, 'patchPage'),
      vi.spyOn(backend.course, 'patchUnit'),
    ] as const;

    await call('Scheme');
    const inUnit: MentionSource = { ...source, id: unit.id, kind: 'unit', containerId: course.id };
    expect(await link()).toEqual({ linked: 0, body: await bodyOf(), renamed: true });
    expect(await link(0, inUnit)).toEqual({ linked: 0, body, renamed: true });
    for (const each of patched) expect(each).not.toHaveBeenCalled();

    await call('Scheme', 'Plan');
    expect((await link(0, inUnit)).linked).toBe(1);
  });

  it('is not written where the name is lost between two tries', async () => {
    const { backend, call, link } = await made();
    const patched = vi.spyOn(backend.wiki, 'patchPage').mockImplementation(async () => {
      await call();
      throw new BackendError(409);
    });
    expect(await link()).toMatchObject({ linked: 0, renamed: true });
    expect(patched).toHaveBeenCalledTimes(1);
  });
});

describe('a card that says the name', () => {
  /** The seed's card "Alpha" with this body, which the page may be linked in. */
  async function saying(body: DocNode) {
    const { source, world, ...rest } = await made();
    const card = [...world.blocks.values()].find((block) => block.title === 'Alpha');
    if (!card) throw new Error('the seed has no card');
    card.body = body;
    const { id, containerId } = card;
    const from: MentionSource = { ...source, id, kind: 'card', containerId };
    return { ...rest, from };
  }
  /** What becomes of it, and whether the server was asked. */
  async function linked(body: DocNode) {
    const { backend, link, from } = await saying(body);
    const asked = vi.spyOn(backend.knowledge, 'linkMention');
    return { done: await link(0, from), asked: asked.mock.calls.length, from };
  }
  const many = words('Plan '.repeat(MENTIONS_MAX + 20));

  it('is read once the names of the page are known, and the server is asked right after', async () => {
    const { backend, call, link, from } = await saying(text('The Plan'));
    const names = vi.spyOn(backend.knowledge, 'properties');
    const read = vi.spyOn(backend, 'card');
    const asked = vi.spyOn(backend.knowledge, 'linkMention');
    let come = (): void => undefined;
    names.mockReturnValueOnce(
      new Promise((resolve) => {
        come = () => {
          resolve({ aliases: ['Plan'], tags: [], properties: [] });
        };
      }),
    );
    const done = link(0, from);
    await settled();
    expect(names).toHaveBeenCalledTimes(1);
    expect(read).not.toHaveBeenCalled();
    come();
    expect((await done).linked).toBe(1);
    // The names are not asked for again between the card and the server's answer.
    expect(names).toHaveBeenCalledTimes(1);
    const [first] = read.mock.invocationCallOrder;
    expect(first).toBeLessThan(asked.mock.invocationCallOrder[0] ?? 0);

    // Where the name is lost, the card is not read at all.
    await call();
    read.mockClear();
    expect(await link(0, from)).toEqual({ linked: 0, body: undefined, renamed: true });
    expect(read).not.toHaveBeenCalled();
    expect(asked).toHaveBeenCalledTimes(1);
  });

  it('is linked by the server where what it replaces is safe', async () => {
    expect(await linked(doc(paragraph(many)))).toMatchObject({ done: { linked: 1 }, asked: 1 });
  });

  it('is not where a link by title past the mentions shown is what a comment is about', async () => {
    const body = doc(paragraph(many), paragraph(words('See '), commented('[[Plan]]')));
    const { done, asked, from } = await linked(body);
    expect(done).toEqual({ linked: 0, body });
    expect(asked).toBe(0);
    expect(tellMentions(body, from)).toMatchObject({
      links: 0,
      contexts: [{ before: 'See ', matched: '[[Plan]]', after: '' }],
    });
  });

  it('tells the mention that is in the way, not another that is safe', async () => {
    const { from } = await linked(text('Plan_v2 and the Plan'));
    const body = text('Plan_v2 and the Plan');
    expect(tellMentions(body, from)).toMatchObject({
      links: 0,
      contexts: [{ before: '', matched: 'Plan', after: '_v2 and the Plan' }],
    });
    // A page is written from here, and what is in the way in a card is only left in it.
    expect(tellMentions(body, { ...from, kind: 'page' })).toMatchObject({
      links: 1,
      contexts: [{ before: 'Plan_v2 and the ', matched: 'Plan', after: '' }],
    });
  });

  it('tells what the server links before the other mentions', async () => {
    const { from } = await linked(text('Nothing'));
    const { links, contexts } = tellMentions(text('The Plan, the [[Plan]]'), from);
    expect(links).toBe(1);
    expect(contexts.map(({ matched }) => matched)).toEqual(['[[Plan]]', 'Plan']);
  });
});
