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

/** What a text says of the page, for the line that tells it. */
export interface ToldMentions {
  /**
   * The words around each mention that may be linked, what a press links first in a card before
   * the others; or, where nothing may be, around what is in the way.
   */
  readonly contexts: readonly TextContext[];
  /** How many of them one press may link: in a card only what the server does by itself. */
  readonly links: number;
}

export function tellMentions(body: DocNode | null, { kind, term }: MentionSource): ToldMentions {
  const mentions = mentionsIn(body, term);
  const safe = mentions.filter((mention) => mention.safe);
  const contextsOf = (told: readonly BodyMention[]) => told.map((mention) => mention.context);
  if (kind !== 'card') {
    return { contexts: contextsOf(safe.length > 0 ? safe : mentions), links: safe.length };
  }
  const server = serverLinks(body, term);
  if (!server.safe) return { contexts: contextsOf(server.mentions), links: 0 };
  const others = safe.filter(
    ({ block, from }) =>
      !server.mentions.some((each) => each.block === block && each.from === from),
  );
  return { contexts: contextsOf([...server.mentions, ...others]), links: 1 };
}

/** Which of the mentions told of a text are to be linked, and the words each was told with. */
export interface Chosen {
  /** Its place among `contexts`, or all of them. */
  readonly which: number | 'all';
  /** As `tellMentions` told them; none where the text was not read before it is linked. */
  readonly contexts: readonly TextContext[] | undefined;
}

const sameContext = (a: TextContext | undefined, b: TextContext | undefined): boolean =>
  a?.before === b?.before && a?.matched === b?.matched && a?.after === b?.after;

/**
 * Where what was chosen of the mentions told before stands among those told `now`; none
 * where that cannot be said for certain, as the words around it were changed since. One
 * said several times with the same words is known by its place among those, as long as
 * there are as many of them. All are all only while they are the very ones told.
 */
function chosenNow(
  { which, contexts: before }: Chosen,
  now: readonly TextContext[],
): number | 'all' | undefined {
  if (!before) return which;
  if (which === 'all') {
    const same =
      before.length === now.length && before.every((each, at) => sameContext(each, now[at]));
    return same ? which : undefined;
  }
  const wanted = before[which];
  if (!wanted) return undefined;
  const placesIn = (contexts: readonly TextContext[]): number[] =>
    contexts.flatMap((each, at) => (sameContext(each, wanted) ? [at] : []));
  const [then, since] = [placesIn(before), placesIn(now)];
  return then.length === since.length ? since[then.indexOf(which)] : undefined;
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
  told: readonly TextContext[] | undefined,
): Promise<Linked> {
  const { knowledge } = backend;
  if (!knowledge) return { linked: 0, body: undefined };
  if (!(await isCalled(backend, target, source.term))) {
    return { linked: 0, body: undefined, renamed: true };
  }
  const { body } = await readSource(backend, source);
  const { safe, mentions } = serverLinks(body, source.term);
  // What the server links is told first (`tellMentions`), in its order.
  const asTold = !told || mentions.every(({ context }, at) => sameContext(context, told[at]));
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
 * page is no longer called what the text says, and none where the words around
 * what was chosen are no longer those it was told with (`chosenNow`).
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
    return linkInCard(backend, workspaceId, target, source, chosen.contexts);
  }
  let told = chosen.contexts;
  for (let tries = 1; ; tries += 1) {
    const { body, updatedAt } = await readSource(backend, source);
    const { contexts, links } = tellMentions(body, source);
    // Not told before it was chosen: it is what the first reading says that was.
    told ??= contexts;
    const which = chosenNow({ which: chosen.which, contexts: told }, contexts);
    if (!body || links === 0 || which === undefined) return { linked: 0, body };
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
