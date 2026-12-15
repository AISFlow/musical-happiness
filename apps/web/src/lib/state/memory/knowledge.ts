/**
 * What pages say of themselves and of each other, for the backend in memory,
 * as the server answers it (crates/server/src/app/knowledge.rs and
 * crates/model/src/knowledge/): a page's front matter kept in its fields, the
 * page a link by title waits for, what says a note's name without linking it
 * (never in a diary), and the pages found by their tags and properties. A
 * canvas comes in as cards; no ZIP of a vault is written here.
 */
import type { DocNode } from '../../editor/schema.ts';
import { findMention, titleKey, titleLinksIn } from '../../logic/title-links.ts';
import { BackendError, type DownloadedFile } from '../backend.ts';
import {
  ALIASES_MAX,
  PROPERTIES_MAX,
  TAGS_MAX,
  UNLINKED_MENTIONS_MAX,
  type CanvasImported,
  type Knowledge,
  type NoteQuery,
  type NoteRow,
  type NotesFound,
  type PageFrontmatter,
  type PageProperty,
  type StubPageMade,
  type UnlinkedMention,
} from '../knowledge-types.ts';
import type { LinkedBlock } from '../references.ts';
import type { CardDraft } from '../backend-model.ts';
import type { MemoryWikis } from './wikis.ts';

import { memberRole, reads } from './container-access.ts';
import { fail } from './refuse.ts';
import { pageOf } from './shapes.ts';
import type { StoredBlock, World } from './world.ts';

/** The field of a page's fields that holds its front matter (the server's `frontmatter`). */
const FIELD = 'frontmatter';

/** What this needs of the backend in memory. */
export interface KnowledgeHost {
  readonly world: World;
  readonly userId: string;
  readonly wiki: MemoryWikis;
  createCard(boardId: string, draft: CardDraft): Promise<{ id: string }>;
  gate(method: string): Promise<void>;
}

/** Each name once with its original index, whatever its case, trimmed, empty ones left out. */
function onceIndexed(
  names: readonly string[],
  clean: (name: string) => string = (name) => name,
): { index: number; value: string }[] {
  const seen = new Set<string>();
  const kept: { index: number; value: string }[] = [];
  for (let index = 0; index < names.length; index += 1) {
    const value = clean((names[index] ?? '').trim());
    const key = titleKey(value);
    if (value !== '' && !seen.has(key)) {
      seen.add(key);
      kept.push({ index, value });
    }
  }
  return kept;
}

/** Each name once, whatever its case, trimmed, empty ones left out. */
const once = (names: readonly string[], clean?: (name: string) => string): string[] =>
  onceIndexed(names, clean).map(({ value }) => value);

const URL_SCHEMES = ['http://', 'https://', 'mailto:'];

function urlRefusal(value: unknown): 'too_long' | 'invalid_format' | undefined {
  if (typeof value !== 'string') return 'invalid_format';
  if (Array.from(value).length > 500) return 'too_long';
  // eslint-disable-next-line no-control-regex -- matches server `is_address` control-char check
  if (/[\s\u0000-\u001f\u007f-\u009f]/.test(value)) return 'invalid_format';
  const low = value.toLowerCase();
  return URL_SCHEMES.some((s) => low.startsWith(s) && low.length > s.length)
    ? undefined
    : 'invalid_format';
}

/** The front matter as the server keeps it, or a refusal at the member it does not take. */
function cleaned(written: PageFrontmatter): PageFrontmatter {
  const aliases = onceIndexed(written.aliases);
  const tags = onceIndexed(written.tags, (tag) => tag.replace(/^#+/, ''));
  const keys = new Set<string>();
  const properties: { index: number; prop: PageProperty }[] = [];
  for (const [index, raw] of written.properties.entries()) {
    const key = titleKey(raw.key);
    if (key === '' || keys.has(key)) continue;
    keys.add(key);
    const value = typeof raw.value === 'string' ? raw.value.trim() : raw.value;
    properties.push({ index, prop: { ...raw, key: raw.key.trim(), value } });
  }
  if (aliases.length > ALIASES_MAX)
    fail(400, 'too many other names', { field: 'aliases', reason: 'too_long' });
  const badTag = tags.find(({ value }) => /[\s#,]/.test(value));
  if (badTag)
    fail(400, 'a tag has no space', {
      field: `${badTag.index}`,
      within: 'tags',
      reason: 'invalid_format',
    });
  if (tags.length > TAGS_MAX) fail(400, 'too many tags', { field: 'tags', reason: 'too_long' });
  if (properties.length > PROPERTIES_MAX)
    fail(400, 'too many properties', { field: 'properties', reason: 'too_long' });
  for (const { index, prop } of properties) {
    const reason = prop.type === 'url' ? urlRefusal(prop.value) : undefined;
    if (reason)
      fail(400, 'invalid url property', { field: 'value', within: `properties/${index}`, reason });
  }
  return {
    aliases: aliases.map(({ value }) => value),
    tags: tags.map(({ value }) => value),
    properties: properties.map(({ prop }) => prop),
  };
}

export function frontmatterOf(block: StoredBlock): PageFrontmatter {
  const kept = block.fields[FIELD] as Partial<PageFrontmatter> | undefined;
  return {
    aliases: kept?.aliases ?? [],
    tags: kept?.tags ?? [],
    properties: kept?.properties ?? [],
  };
}

/** Whether a text node is code or a link, which no mention or link by title is read in. */
const held = (node: DocNode): boolean =>
  (node.marks ?? []).some((mark) => mark.type === 'code' || mark.type === 'link');

/** The texts of a body a reader reads, outside code. */
function textsOf(node: DocNode | null | undefined): string[] {
  if (!node || node.type === 'codeBlock') return [];
  if (node.type === 'text') return held(node) ? [] : [node.text ?? ''];
  return (node.content ?? []).flatMap(textsOf);
}

/** Whether a body names the block by a reference. */
function names(node: DocNode | null | undefined, id: string): boolean {
  if (!node) return false;
  if (node.type === 'reference' && node.attrs?.id === id) return true;
  return (node.content ?? []).some((child) => names(child, id));
}

/**
 * The body with a reference to `id` in the place of the spans `find` gives of
 * its texts, the first alone where `first` is so; none where it gave none.
 */
function rewritten(
  body: DocNode,
  find: (text: string) => [number, number][],
  id: string,
  first: boolean,
): DocNode | undefined {
  const walked = { done: false };
  const walk = (node: DocNode): DocNode => {
    if (node.type === 'codeBlock' || (first && walked.done)) return node;
    if (!node.content) return node;
    const content = node.content.flatMap((child): DocNode[] => {
      if (child.type !== 'text' || held(child) || (first && walked.done)) return [walk(child)];
      const text = child.text ?? '';
      const spans = find(text).slice(0, first ? 1 : undefined);
      if (spans.length === 0) return [child];
      walked.done = true;
      const marks = child.marks ? { marks: child.marks } : {};
      const out: DocNode[] = [];
      let at = 0;
      for (const [from, to] of spans) {
        if (from > at) out.push({ type: 'text', text: text.slice(at, from), ...marks });
        out.push({ type: 'reference', attrs: { id } });
        at = to;
      }
      if (at < text.length) out.push({ type: 'text', text: text.slice(at), ...marks });
      return out;
    });
    return { ...node, content };
  };
  const next = walk(body);
  return walked.done ? next : undefined;
}

export class MemoryKnowledge implements Knowledge {
  readonly #host: KnowledgeHost;

  constructor(host: KnowledgeHost) {
    this.#host = host;
  }

  get #world(): World {
    return this.#host.world;
  }

  #page(wikiId: string, pageId: string): StoredBlock {
    const page = this.#world.blocks.get(pageId);
    if (!reads(this.#world, this.#host.userId, wikiId) || page?.containerId !== wikiId) {
      fail(404, 'page not found');
    }
    return page;
  }

  #mayWrite(containerId: string): void {
    const role = memberRole(this.#world, this.#host.userId, containerId, 'any');
    if (role !== 'admin' && role !== 'editor') fail(403, 'only editors may write it');
  }

  /** The pages, cards and units of the workspace's containers the reader reads; nothing of a diary. */
  #notes(workspaceId: string): StoredBlock[] {
    const looked = new Set(
      [...this.#world.containers.values()]
        .filter(
          (each) =>
            each.workspaceId === workspaceId &&
            !each.isTemplate &&
            (each.kind === 'board' || each.kind === 'wiki' || each.kind === 'course') &&
            reads(this.#world, this.#host.userId, each.id),
        )
        .map((each) => each.id),
    );
    return [...this.#world.blocks.values()].filter(
      (block) =>
        looked.has(block.containerId) &&
        (block.type === 'card' || block.type === 'page' || block.type === 'unit'),
    );
  }

  #linked(block: StoredBlock): LinkedBlock {
    const container = this.#world.containers.get(block.containerId);
    const kind = block.type === 'page' ? 'page' : block.type === 'unit' ? 'unit' : 'card';
    return {
      id: block.id,
      kind,
      title: block.title,
      icon: typeof block.fields.icon === 'string' ? block.fields.icon : '',
      containerId: block.containerId,
      containerKind: container?.kind ?? 'board',
    };
  }

  async properties(wikiId: string, pageId: string): Promise<PageFrontmatter> {
    await this.#host.gate('properties');
    return frontmatterOf(this.#page(wikiId, pageId));
  }

  async putProperties(
    wikiId: string,
    pageId: string,
    written: PageFrontmatter,
  ): Promise<PageFrontmatter> {
    await this.#host.gate('putProperties');
    const page = this.#page(wikiId, pageId);
    this.#mayWrite(wikiId);
    const kept = cleaned(written);
    page.fields = { ...page.fields, [FIELD]: kept };
    page.updatedAt = this.#world.now();
    this.#world.tellContainer(wikiId, {
      kind: 'pages',
      containerId: wikiId,
      pages: [pageOf(page)],
    });
    return kept;
  }

  async pageFromStub(wikiId: string, title: string): Promise<StubPageMade> {
    await this.#host.gate('pageFromStub');
    const wanted = titleKey(title);
    if (wanted === '') fail(400, 'a page has a title', { field: 'title' });
    this.#mayWrite(wikiId);
    const pages = [...this.#world.blocks.values()].filter(
      (block) => block.containerId === wikiId && block.type === 'page',
    );
    const found = pages.find(
      (page) =>
        titleKey(page.title) === wanted ||
        frontmatterOf(page).aliases.some((alias) => titleKey(alias) === wanted),
    );
    const page = found ?? (await this.#host.wiki.createPage(wikiId, { title: title.trim() }));
    const pageId = page.id;
    let resolvedStubs = 0;
    let linkedSources = 0;
    const find = (text: string): [number, number][] =>
      titleLinksIn(text)
        .filter((link) => titleKey(link.title) === wanted)
        .map((link): [number, number] => [link.from, link.to]);
    for (const source of pages) {
      if (source.id === pageId || !source.body) continue;
      if (!textsOf(source.body).some((text) => find(text).length > 0)) continue;
      resolvedStubs += 1;
      const body = rewritten(source.body, find, pageId, false);
      if (!body) continue;
      await this.#host.wiki.patchPage(wikiId, source.id, { body, readAt: source.updatedAt });
      linkedSources += 1;
    }
    return { pageId, title: title.trim(), created: !found, resolvedStubs, linkedSources };
  }

  /** The note, where the reader reads it: never a diary's entry. */
  #target(workspaceId: string, blockId: string): StoredBlock {
    const target = this.#notes(workspaceId).find((block) => block.id === blockId);
    if (!target) fail(404, 'block not found');
    return target;
  }

  #terms(target: StoredBlock): string[] {
    return once([target.title, ...(target.type === 'page' ? frontmatterOf(target).aliases : [])]);
  }

  async unlinkedMentions(workspaceId: string, blockId: string): Promise<UnlinkedMention[]> {
    await this.#host.gate('unlinkedMentions');
    const target = this.#target(workspaceId, blockId);
    const terms = this.#terms(target);
    const found: UnlinkedMention[] = [];
    const notes = this.#notes(workspaceId).sort((a, b) => b.updatedAt - a.updatedAt);
    for (const source of notes) {
      if (found.length >= UNLINKED_MENTIONS_MAX) break;
      if (source.id === blockId || !source.body || names(source.body, blockId)) continue;
      for (const text of textsOf(source.body)) {
        const term = terms.find((each) => findMention(text, each));
        const span = term === undefined ? undefined : findMention(text, term);
        if (term === undefined || !span) continue;
        const container = this.#world.containers.get(source.containerId);
        const linked = this.#linked(source);
        found.push({
          sourceId: source.id,
          sourceKind: linked.kind === 'page' || linked.kind === 'unit' ? linked.kind : 'card',
          sourceTitle: source.title,
          containerId: source.containerId,
          containerTitle: container?.title ?? '',
          snippet: text.slice(Math.max(0, span[0] - 40), span[1] + 40),
          matchedTerm: term,
        });
        break;
      }
    }
    return found;
  }

  async linkMention(
    workspaceId: string,
    blockId: string,
    sourceId: string,
    term: string,
  ): Promise<LinkedBlock> {
    await this.#host.gate('linkMention');
    const target = this.#target(workspaceId, blockId);
    if (!this.#terms(target).some((each) => titleKey(each) === titleKey(term))) {
      fail(400, 'the term is no name of the note', { field: 'term' });
    }
    const source = this.#target(workspaceId, sourceId);
    this.#mayWrite(source.containerId);
    const find = (text: string): [number, number][] => {
      const span = findMention(text, term.trim());
      return span ? [span] : [];
    };
    const body = source.body ? rewritten(source.body, find, blockId, true) : undefined;
    if (!body) throw new BackendError(409, { detail: 'the text no longer mentions the note' });
    if (source.type === 'page') {
      await this.#host.wiki.patchPage(source.containerId, source.id, {
        body,
        readAt: source.updatedAt,
      });
    } else {
      source.body = body;
      source.updatedAt = this.#world.now();
    }
    return this.#linked(source);
  }

  async queryNotes(workspaceId: string, query: NoteQuery): Promise<NotesFound> {
    await this.#host.gate('queryNotes');
    const prefix = titleKey(query.tagPrefix ?? '').replace(/^#+/, '');
    const within = new Set(query.containerIds ?? []);
    const rows = this.#notes(workspaceId)
      .filter(
        (block) => block.type === 'page' && (within.size === 0 || within.has(block.containerId)),
      )
      .map((page): NoteRow => {
        const { aliases, tags, properties } = frontmatterOf(page);
        return {
          id: page.id,
          title: page.title,
          icon: typeof page.fields.icon === 'string' ? page.fields.icon : '',
          containerId: page.containerId,
          containerTitle: this.#world.containers.get(page.containerId)?.title ?? '',
          createdAt: page.createdAt,
          updatedAt: page.updatedAt,
          aliases,
          tags,
          properties,
        };
      })
      .filter(
        (row) =>
          prefix === '' ||
          row.tags.some(
            (tag) => titleKey(tag) === prefix || titleKey(tag).startsWith(`${prefix}/`),
          ),
      )
      .filter((row) => (query.propertyFilters ?? []).every((filter) => passes(row, filter)));
    rows.sort(order(query));
    const limit = query.limit ?? 50;
    return { notes: rows.slice(0, limit), truncated: rows.length > limit };
  }

  async exportCanvas(boardId: string, viewId: string): Promise<DownloadedFile> {
    await this.#host.gate('exportCanvas');
    if (!reads(this.#world, this.#host.userId, boardId)) fail(404, 'board not found');
    const cards = [...this.#world.blocks.values()].filter(
      (block) => block.containerId === boardId && block.type === 'card',
    );
    const nodes = cards.map((card, index) => ({
      id: card.id,
      type: 'text',
      x: (index % 4) * 320,
      y: Math.floor(index / 4) * 200,
      width: 280,
      height: 160,
      text: `# ${card.title}`,
    }));
    const view = this.#world.blocks.get(viewId);
    const bytes = new Blob([JSON.stringify({ nodes, edges: [] }, null, 2)], {
      type: 'application/json',
    });
    return { bytes, name: `${view?.title || 'canvas'}.canvas` };
  }

  async importCanvas(
    boardId: string,
    _viewId: string | undefined,
    canvas: Blob,
  ): Promise<CanvasImported> {
    await this.#host.gate('importCanvas');
    this.#mayWrite(boardId);
    let parsed: { nodes?: { type?: string; text?: string }[] };
    try {
      parsed = JSON.parse(await canvas.text()) as typeof parsed;
    } catch {
      fail(400, 'the canvas is no JSON');
    }
    const nodes = parsed.nodes ?? [];
    const texts = nodes.filter((node) => node.type === 'text');
    const createdCardIds: string[] = [];
    for (const node of texts) {
      const title =
        (node.text ?? '')
          .split('\n')[0]
          ?.replace(/^#+\s*/, '')
          .trim() ?? '';
      createdCardIds.push((await this.#host.createCard(boardId, { title })).id);
    }
    return {
      createdCardIds,
      skippedNodes: nodes.length - texts.length,
      relations: 0,
      skippedEdges: 0,
      placed: false,
    };
  }

  readonly exportVault = undefined;
}

/** Whether the page's property of the filter's name answers it. */
function passes(row: NoteRow, filter: NonNullable<NoteQuery['propertyFilters']>[number]): boolean {
  const property = row.properties.find((each) => titleKey(each.key) === titleKey(filter.key));
  if (filter.op === 'exists') return property !== undefined;
  if (filter.value === undefined) return false;
  if (!property) return filter.op === 'neq';
  const [have, want] = [property.value, filter.value];
  const [haveLow, wantLow] = [String(have).toLowerCase(), String(want).toLowerCase()];
  if (filter.op === 'eq') return haveLow === wantLow;
  if (filter.op === 'neq') return haveLow !== wantLow;
  if (filter.op === 'contains') return haveLow.includes(wantLow);
  if (filter.op === 'gte')
    return typeof have === 'number' ? have >= Number(want) : String(have) >= String(want);
  return typeof have === 'number' ? have <= Number(want) : String(have) <= String(want);
}

function order(query: NoteQuery): (a: NoteRow, b: NoteRow) => number {
  const way = query.sortDir === 'asc' ? 1 : -1;
  const sortBy = query.sortBy ?? 'updated_at';
  return (a, b) => {
    if (sortBy === 'title') return way * a.title.localeCompare(b.title) || (a.id < b.id ? -1 : 1);
    if (sortBy === 'created_at') return way * (a.createdAt - b.createdAt);
    if (sortBy === 'updated_at') return way * (a.updatedAt - b.updatedAt);
    const key = titleKey(sortBy.slice('property:'.length));
    const of = (row: NoteRow) => row.properties.find((each) => titleKey(each.key) === key)?.value;
    const [x, y] = [of(a), of(b)];
    if (x === undefined || y === undefined) return x === y ? 0 : x === undefined ? 1 : -1;
    return way * (x < y ? -1 : x > y ? 1 : 0);
  };
}
