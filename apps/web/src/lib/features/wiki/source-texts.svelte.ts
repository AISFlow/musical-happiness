/**
 * The texts that name a page of a wiki or say its name: cards, pages and
 * units. What lists them holds no body, so each is read on its own, when it
 * comes into sight or is looked through, a few at a time; and the references
 * put in the place of the page's name in one.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { DocNode } from '$lib/editor/schema.ts';
import { titleKey } from '$lib/logic/title-links.ts';
import {
  linkMentions,
  mentionsIn,
  serverLinks,
  type BodyMention,
  type TextContext,
} from '$lib/logic/wiki-mentions.ts';
import { BackendError, isBackendError, type Backend } from '$lib/state/backend.ts';
import type { UnlinkedMention } from '$lib/state/knowledge-types.ts';
import type { LinkedBlock } from '$lib/state/references.ts';

export type Source = Pick<LinkedBlock, 'id' | 'kind' | 'containerId'>;

/** A text as it was read: `updatedAt` tells whether it was changed since. */
interface SourceText {
  readonly body: DocNode | null;
  readonly updatedAt: number;
}

/** How many texts are read at once. */
const AT_ONCE = 4;
/** How often a text is read again that was changed before the references were in it. */
const TRIES = 3;

function readSource(backend: Backend, { id, kind, containerId }: Source): Promise<SourceText> {
  if (kind === 'card') return backend.card(containerId, id);
  if (kind === 'page' && backend.wiki) return backend.wiki.page(containerId, id);
  if (kind === 'unit' && backend.course) return backend.course.unit(containerId, id);
  return Promise.reject(new BackendError(404));
}

/** Writes a page's or a unit's body whole; no card's is written so from here (`CardPatch`). */
function writeSource(
  backend: Backend,
  { id, kind, containerId }: Source,
  body: DocNode,
  readAt: number,
): Promise<SourceText> {
  if (kind === 'page' && backend.wiki) {
    return backend.wiki.patchPage(containerId, id, { body, readAt });
  }
  if (kind === 'unit' && backend.course) {
    return backend.course.patchUnit(containerId, id, { body, readAt });
  }
  return Promise.reject(new BackendError(404));
}

/** What is told of each text once it is read, `failed` where it was not; read once each. */
export class SourceTexts<S extends Source, Told> {
  readonly #backend: Backend;
  readonly #tell: (body: DocNode | null, source: S) => Told;
  readonly #told = new SvelteMap<string, Told | 'failed'>();
  readonly #asked: Record<string, true> = {};
  readonly #waiting: S[] = [];
  #reading = 0;
  #closed = false;

  constructor(backend: Backend, tell: (body: DocNode | null, source: S) => Told) {
    this.#backend = backend;
    this.#tell = tell;
  }

  /** None while the text is not read yet. */
  of(id: string): Told | 'failed' | undefined {
    return this.#told.get(id);
  }

  /** Reads the text in its turn, unless it was asked for before; nothing once it is closed. */
  want(source: S): void {
    if (this.#closed || this.#asked[source.id]) return;
    this.#asked[source.id] = true;
    this.#waiting.push(source);
    this.#readOn();
  }

  /** Reads the text now, whether or not it was read before. */
  async read(source: S): Promise<Told> {
    const { body } = await readSource(this.#backend, source);
    return this.hold(source, body);
  }

  /** The body as it is now, known without reading it. */
  hold(source: S, body: DocNode | null): Told {
    const told = this.#tell(body, source);
    this.#asked[source.id] = true;
    this.#told.set(source.id, told);
    return told;
  }

  /** Nobody looks any more: nothing more is read, and what is being read is told to nobody. */
  close(): void {
    this.#closed = true;
    this.#waiting.length = 0;
  }

  #readOn(): void {
    while (this.#reading < AT_ONCE) {
      const source = this.#waiting.shift();
      if (!source) return;
      this.#reading += 1;
      void readSource(this.#backend, source)
        .then(
          ({ body }) => {
            // One linked meanwhile is known as it is since.
            if (!this.#closed && !this.#told.has(source.id)) this.hold(source, body);
          },
          () => {
            if (!this.#closed && !this.#told.has(source.id)) this.#told.set(source.id, 'failed');
          },
        )
        .finally(() => {
          this.#reading -= 1;
          this.#readOn();
        });
    }
  }
}

/** The text a mention is in, and the name it says. */
export interface MentionSource extends Source {
  readonly term: string;
}

export function sourceOf(mention: UnlinkedMention): MentionSource {
  return {
    id: mention.sourceId,
    kind: mention.sourceKind,
    containerId: mention.containerId,
    term: mention.matchedTerm,
  };
}

/** What a text says of the page: for the line that tells it, and to find it again. */
export interface ToldMentions {
  /**
   * The words around each mention that may be linked, what a press links first in a card before
   * the others; or, where nothing may be, around what is in the way. They are cut to be shown:
   * those of two mentions may read the same.
   */
  readonly contexts: readonly TextContext[];
  /** The same mentions, each with the whole block it is in, by which it is known again. */
  readonly mentions: readonly BodyMention[];
  /** How many of them one press may link: in a card only what the server does by itself. */
  readonly links: number;
  /** The text itself, as it was read. */
  readonly body: DocNode | null;
}

export function tellMentions(body: DocNode | null, { kind, term }: MentionSource): ToldMentions {
  const all = mentionsIn(body, term);
  const safe = all.filter((mention) => mention.safe);
  const told = (mentions: readonly BodyMention[], links: number): ToldMentions => ({
    contexts: mentions.map((mention) => mention.context),
    mentions,
    links,
    body,
  });
  if (kind !== 'card') return told(safe.length > 0 ? safe : all, safe.length);
  const server = serverLinks(body, term);
  if (!server.safe) return told(server.mentions, 0);
  const others = safe.filter(
    ({ block, from }) =>
      !server.mentions.some((each) => each.block === block && each.from === from),
  );
  return told([...server.mentions, ...others], 1);
}

/** Which of the mentions told of a text are to be linked. */
export interface Chosen {
  /** Its place among those told, or all of them. */
  readonly which: number | 'all';
  /** The text as it was told when that was chosen. */
  readonly told: ToldMentions;
}

const same = (first: unknown, second: unknown): boolean =>
  JSON.stringify(first) === JSON.stringify(second);

/** The blocks the mentions are in, each once; where in a block they are, the block says. */
const blocksOf = ({ mentions }: ToldMentions) => [...new Set(mentions.map(({ block }) => block))];

/**
 * Where what was chosen of the mentions told before is among those told `now`; none where
 * that cannot be said for certain. One is known by the whole block it is in, wherever that
 * is by now, and not by the words it was shown with, which another's may be too. Where
 * there is more than one such block, the place alone tells them apart, and that only in a
 * text nobody has changed. All are all only while they are the very ones told.
 */
function chosenNow({ which, told }: Chosen, now: ToldMentions): number | 'all' | undefined {
  if (which === 'all') return same(blocksOf(told), blocksOf(now)) ? which : undefined;
  const wanted = told.mentions[which];
  if (!wanted) return undefined;
  const placesIn = ({ mentions }: ToldMentions): number[] =>
    mentions.flatMap((each, at) =>
      each.from === wanted.from && same(each.block, wanted.block) ? [at] : [],
    );
  const [place, ...others] = placesIn(now);
  if (others.length === 0 && placesIn(told).length === 1) return place;
  return same(told.body, now.body) ? which : undefined;
}

/** The page the references are to. */
export interface LinkTarget {
  readonly wikiId: string;
  readonly pageId: string;
}

/** Whether the page is called `term` now, by its title or by another name of it. */
async function isCalled(
  backend: Backend,
  { wikiId, pageId }: LinkTarget,
  term: string,
): Promise<boolean> {
  if (!backend.wiki || !backend.knowledge) throw new BackendError(404);
  const [{ title }, { aliases }] = await Promise.all([
    backend.wiki.page(wikiId, pageId),
    backend.knowledge.properties(wikiId, pageId),
  ]);
  const wanted = titleKey(term);
  return [title, ...aliases].some((name) => titleKey(name) === wanted);
}

/**
 * What became of a text: how many references were put in it, and its body since; none if not
 * known. Nothing is linked in one that no longer says what was chosen of it as it was told.
 */
export interface Linked {
  readonly linked: number;
  readonly body: DocNode | null | undefined;
  /** The page is called so no longer, and nothing was linked: what listed the text is out of date. */
  readonly renamed?: true;
}

/**
 * Has the server link what it links by itself in a card (`serverLinks`), where
 * all of that is safe and was told as it stands. The server looks for it in the
 * card as it is by then, and writes nothing else of it, so the page's names are
 * asked for first, and nothing is between the look at the card and the server's.
 */
async function linkInCard(
  backend: Backend,
  workspaceId: string,
  target: LinkTarget,
  source: MentionSource,
  told: ToldMentions,
): Promise<Linked> {
  const { knowledge } = backend;
  if (!knowledge) return { linked: 0, body: undefined };
  if (!(await isCalled(backend, target, source.term))) {
    return { linked: 0, body: undefined, renamed: true };
  }
  const { body } = await readSource(backend, source);
  const { safe, mentions } = serverLinks(body, source.term);
  const now = tellMentions(body, source);
  // What the server links is told first (`tellMentions`), in its order.
  const asTold = mentions.every((_, at) => chosenNow({ which: at, told }, now) === at);
  if (!safe || !asTold) return { linked: 0, body };
  await knowledge.linkMention(workspaceId, target.pageId, source.id, source.term);
  // It is linked, whether or not it can be read again to tell what else is in it.
  const since = await readSource(backend, source).then(
    (text) => text.body,
    () => undefined,
  );
  return { linked: 1, body: since };
}

/**
 * Puts a reference to the page `target` in the place of what was chosen of the
 * mentions in the text. The text is read as it is now, and only what is safe to
 * replace in it is (logic/wiki-mentions.ts): none where nothing is, none where the
 * page is no longer called what the text says, and none where what was chosen is
 * not found again as it was told (`chosenNow`).
 *
 * A page's or a unit's body is written once, whole, against what was read; one
 * that was changed meanwhile is read again, and what was chosen looked for anew
 * in it. A card's is written by the server, which chooses the mention.
 */
export async function linkInSource(
  backend: Backend,
  workspaceId: string,
  target: LinkTarget,
  source: MentionSource,
  chosen: Chosen,
): Promise<Linked> {
  if (source.kind === 'card') {
    return linkInCard(backend, workspaceId, target, source, chosen.told);
  }
  for (let tries = 1; ; tries += 1) {
    const { body, updatedAt } = await readSource(backend, source);
    const now = tellMentions(body, source);
    const which = chosenNow(chosen, now);
    if (!body || now.links === 0 || which === undefined) return { linked: 0, body };
    const written = linkMentions(body, source.term, target.pageId, which);
    if (written.linked === 0) return { linked: 0, body };
    if (!(await isCalled(backend, target, source.term))) {
      return { linked: 0, body, renamed: true };
    }
    try {
      const saved = await writeSource(backend, source, written.body, updatedAt);
      return { linked: written.linked, body: saved.body };
    } catch (error) {
      if (!isBackendError(error) || error.status !== 409 || tries === TRIES) throw error;
    }
  }
}
