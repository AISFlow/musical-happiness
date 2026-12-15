/**
 * A vault's notes in the backend in memory (state/memory/knowledge.ts), as
 * the server answers them: a page's front matter, written whole and kept
 * cleaned; a link by title that waits for its page made one by pressing it,
 * the page found by its title or another name, every waiting link of the
 * wiki then a reference; the texts that mention a note without linking it,
 * never a diary's; and the questions of the notes by tag and property.
 */
import { describe, expect, it } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import { isBackendError } from '$lib/state/backend.ts';

import { setup } from './support.ts';

const said = (...texts: string[]): DocNode => ({
  type: 'doc',
  content: texts.map((value) => ({ type: 'paragraph', content: [{ type: 'text', text: value }] })),
});

async function status(promise: Promise<unknown>): Promise<number> {
  try {
    await promise;
  } catch (error) {
    if (isBackendError(error)) return error.status;
    throw error;
  }
  return 200;
}

async function aWiki() {
  const made = setup();
  const workspaceId = made.world.workspace.id;
  const wikis = made.backend.wiki;
  const wiki = await wikis.createWiki(workspaceId, { title: 'Handbook', visibility: 'private' });
  const page = async (title: string, ...texts: string[]) => {
    const created = await wikis.createPage(wiki.id, { title });
    if (texts.length === 0) return created;
    const now = await wikis.page(wiki.id, created.id);
    await wikis.patchPage(wiki.id, created.id, { body: said(...texts), readAt: now.updatedAt });
    return created;
  };
  return { ...made, workspaceId, wikis, wiki, page, knowledge: made.backend.knowledge };
}

describe('front matter', () => {
  it('is written whole, and kept trimmed, without a tag’s # and a second name the same', async () => {
    const { knowledge, wiki, page } = await aWiki();
    const road = await page('Road plan');
    expect(await knowledge.properties(wiki.id, road.id)).toEqual({
      aliases: [],
      tags: [],
      properties: [],
    });
    const kept = await knowledge.putProperties(wiki.id, road.id, {
      aliases: [' Roads ', 'roads'],
      tags: ['#project/road'],
      properties: [{ key: ' status ', type: 'select', value: 'doing' }],
    });
    expect(kept).toEqual({
      aliases: ['Roads'],
      tags: ['project/road'],
      properties: [{ key: 'status', type: 'select', value: 'doing' }],
    });
    expect(await knowledge.properties(wiki.id, road.id)).toEqual(kept);
  });

  it('is refused one not on the wiki', async () => {
    const { other, wiki, page } = await aWiki();
    const road = await page('Road plan');
    const written = { aliases: [], tags: ['x'], properties: [] };
    expect(await status(other.knowledge.putProperties(wiki.id, road.id, written))).toBe(404);
  });

  it('validates url properties against allowed schemes, whitespace, and length', async () => {
    const { knowledge, wiki, page } = await aWiki();
    const road = await page('Road plan');

    const accepted = await knowledge.putProperties(wiki.id, road.id, {
      aliases: [],
      tags: [],
      properties: [
        { key: 'web', type: 'url', value: 'https://example.com/a' },
        { key: 'plain', type: 'url', value: 'http://example.com' },
        { key: 'mail', type: 'url', value: 'mailto:ada@example.com' },
      ],
    });
    expect(accepted.properties.map((p) => p.value)).toEqual([
      'https://example.com/a',
      'http://example.com',
      'mailto:ada@example.com',
    ]);

    for (const [value, reason] of [
      ['javascript:alert(1)', 'invalid_format'],
      ['data:text/html,<script>alert(1)</script>', 'invalid_format'],
      ['https://example.com/has space', 'invalid_format'],
      [`https://example.com/${'a'.repeat(500)}`, 'too_long'],
    ] as const) {
      let caught: unknown;
      try {
        await knowledge.putProperties(wiki.id, road.id, {
          aliases: [],
          tags: [],
          properties: [{ key: 'link', type: 'url', value }],
        });
      } catch (error) {
        caught = error;
      }
      expect(isBackendError(caught)).toBe(true);
      if (isBackendError(caught)) {
        expect(caught.status).toBe(400);
        expect(caught.errors[0]).toMatchObject({
          pointer: '/properties/0/value',
          reason,
        });
      }
    }
  });
});

describe('links by title that wait for their page', () => {
  it('makes the page, and every link of the wiki to its title a reference to it', async () => {
    const { knowledge, wikis, wiki, page } = await aWiki();
    const index = await page('Index', 'see [[Road Plan]] and [[road plan|it]]');
    const made = await knowledge.pageFromStub(wiki.id, 'Road plan');
    expect(made).toMatchObject({ title: 'Road plan', created: true, resolvedStubs: 1 });
    const { body } = await wikis.page(wiki.id, index.id);
    const references = body?.content?.[0]?.content?.filter((node) => node.type === 'reference');
    expect(references?.map((node) => node.attrs?.id)).toEqual([made.pageId, made.pageId]);
  });

  it('finds the page there is by its title or another name, and makes none', async () => {
    const { knowledge, wiki, page } = await aWiki();
    const road = await page('Road plan');
    await knowledge.putProperties(wiki.id, road.id, {
      aliases: ['Roads'],
      tags: [],
      properties: [],
    });
    expect(await knowledge.pageFromStub(wiki.id, 'roads')).toMatchObject({
      pageId: road.id,
      created: false,
    });
  });
});

describe('unlinked mentions', () => {
  it('finds the texts that name a page without linking it, and links one', async () => {
    const { knowledge, workspaceId, page } = await aWiki();
    const road = await page('Road plan');
    const log = await page('Log', 'The road plan slipped.');
    await page('Linked', 'nothing here');
    const found = await knowledge.unlinkedMentions(workspaceId, road.id);
    expect(found.map((each) => [each.sourceId, each.matchedTerm])).toEqual([[log.id, 'Road plan']]);
    const linked = await knowledge.linkMention(workspaceId, road.id, log.id, 'Road plan');
    expect(linked.id).toBe(log.id);
    expect(await knowledge.unlinkedMentions(workspaceId, road.id)).toEqual([]);
  });

  it('never tells of a diary’s entry', async () => {
    const { backend, world, knowledge } = await aWiki();
    const own = (await backend.workspaces()).find((each) => each.kind === 'personal');
    if (!own) throw new Error('no own space');
    const notes = await backend.wiki.createWiki(own.id, { title: 'Mine', visibility: 'private' });
    const road = await backend.wiki.createPage(notes.id, { title: 'Road plan' });
    const diary = await backend.diary.createDiary(own.id, { title: 'Days' });
    const entry = await backend.diary.createEntry(diary.id, '2026-12-01' as never);
    const stored = world.blocks.get(entry.id);
    if (!stored) throw new Error('the entry is not stored');
    stored.body = said('The road plan, again.');
    expect(await knowledge.unlinkedMentions(own.id, road.id)).toEqual([]);
    expect(await status(knowledge.unlinkedMentions(own.id, entry.id))).toBe(404);
  });
});

describe('questions of the notes', () => {
  it('finds the pages under a tag that answer the filters, in order', async () => {
    const { knowledge, workspaceId, wiki, page } = await aWiki();
    const road = await page('Road plan');
    const rail = await page('Rail plan');
    const other = await page('Other');
    const tagged = (tags: string[], status: string) => ({
      aliases: [],
      tags,
      properties: [{ key: 'status', type: 'select' as const, value: status }],
    });
    await knowledge.putProperties(wiki.id, road.id, tagged(['project/road'], 'doing'));
    await knowledge.putProperties(wiki.id, rail.id, tagged(['project'], 'done'));
    await knowledge.putProperties(wiki.id, other.id, tagged(['projects'], 'doing'));
    const all = await knowledge.queryNotes(workspaceId, {
      tagPrefix: '#Project',
      sortBy: 'title',
      sortDir: 'asc',
    });
    expect(all.notes.map((row) => row.title)).toEqual(['Rail plan', 'Road plan']);
    const doing = await knowledge.queryNotes(workspaceId, {
      tagPrefix: 'project',
      propertyFilters: [{ key: 'status', op: 'eq', value: 'doing' }],
    });
    expect(doing.notes.map((row) => row.id)).toEqual([road.id]);
    const one = await knowledge.queryNotes(workspaceId, { tagPrefix: 'project', limit: 1 });
    expect(one).toMatchObject({ truncated: true });

    const bare = await page('Bare');
    await knowledge.putProperties(wiki.id, bare.id, {
      aliases: [],
      tags: ['project/bare'],
      properties: [],
    });
    const notDone = await knowledge.queryNotes(workspaceId, {
      tagPrefix: 'project',
      propertyFilters: [{ key: 'status', op: 'neq', value: 'done' }],
      sortBy: 'title',
      sortDir: 'asc',
    });
    expect(notDone.notes.map((row) => row.title)).toEqual(['Bare', 'Road plan']);
  });
});
