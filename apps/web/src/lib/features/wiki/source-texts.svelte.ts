/**
 * The texts that name a page of a wiki or say its name: cards, pages and
 * units. What lists them holds no body, so each is read on its own, when it
 * comes into sight or is looked through, a few at a time; and the references
 * put in the place of the page's name in one.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { DocNode } from '$lib/editor/schema.ts';
import {
  linkMentions,
  mentionsIn,
  serverLinksSafely,
  type BodyMention,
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

  constructor(backend: Backend, tell: (body: DocNode | null, source: S) => Told) {
    this.#backend = backend;
    this.#tell = tell;
  }

  /** None while the text is not read yet. */
  of(id: string): Told | 'failed' | undefined {
    return this.#told.get(id);
  }

  /** Reads the text in its turn, unless it was asked for before. */
  want(source: S): void {
    if (this.#asked[source.id]) return;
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

  /** Reads nothing more that is waiting for its turn. */
  close(): void {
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
            if (!this.#told.has(source.id)) this.hold(source, body);
          },
          () => {
            this.#told.set(source.id, 'failed');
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

/** How many of the mentions one press may link: of a card the server links the first alone. */
export function linkable(kind: Source['kind'], mentions: readonly BodyMention[]): number {
  if (kind === 'card') return serverLinksSafely(mentions) ? 1 : 0;
  return mentions.filter((mention) => mention.safe).length;
}

/** What became of a text: how many references were put in it, and its body since; none if not known. */
export interface Linked {
  readonly linked: number;
  readonly body: DocNode | null | undefined;
}

/**
 * Puts a reference to the page `pageId` in the place of the first mention in
 * the text, or of all of them. The text is read as it is now, and only what is
 * safe to replace in it is (logic/wiki-mentions.ts): none where nothing is.
 *
 * A page's or a unit's body is written once, whole, against what was read; one
 * that was changed meanwhile is read again. A card's is written by the server,
 * a mention at a time.
 */
export async function linkInSource(
  backend: Backend,
  workspaceId: string,
  pageId: string,
  source: MentionSource,
  which: 'first' | 'all',
): Promise<Linked> {
  for (let tries = 1; ; tries += 1) {
    const { body, updatedAt } = await readSource(backend, source);
    if (source.kind === 'card') {
      if (!backend.knowledge || !serverLinksSafely(mentionsIn(body, source.term))) {
        return { linked: 0, body };
      }
      await backend.knowledge.linkMention(workspaceId, pageId, source.id, source.term);
      // It is linked, whether or not it can be read again to tell what else is in it.
      const since = await readSource(backend, source).then(
        (text) => text.body,
        () => undefined,
      );
      return { linked: 1, body: since };
    }
    const written = body ? linkMentions(body, source.term, pageId, which) : undefined;
    if (!written || written.linked === 0) return { linked: 0, body };
    try {
      const saved = await writeSource(backend, source, written.body, updatedAt);
      return { linked: written.linked, body: saved.body };
    } catch (error) {
      if (!isBackendError(error) || error.status !== 409 || tries === TRIES) throw error;
    }
  }
}
