/**
 * The papers the references of a canvas name, by citation key, as the reader
 * may see them (`resolveCitekeys`): the keys asked for in one turn are asked
 * together, those asked for meanwhile right after. A key of a paper the reader
 * does not see, one that names none, and every key where the reader has no
 * library (a public link) are `null`. Two spellings of one key are one key, as
 * they are for the server (crates/model/src/paper/citekey.rs).
 *
 * No change tells that a paper was shared or is no longer: what is known is
 * asked for again (`refresh`) when changes may have been missed, when the
 * reader comes back to the page, and before a picture is made of it.
 */
import { on } from 'svelte/events';
import { SvelteMap } from 'svelte/reactivity';

import type { LibraryItemView } from '$lib/state/library-types.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CanvasItem } from '$lib/logic/canvas-items.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** How many keys the server resolves at once. */
const KEYS_AT_ONCE = 50;
const NONE: ReadonlySet<string> = new Set();

export class CitedPapers {
  readonly #workspace: Workspace;
  readonly #known = new SvelteMap<string, LibraryItemView | null>();
  /** Keys to ask for next, and those asked for: requests, never rendered. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- see above
  #pending = new Set<string>();
  #inFlight = NONE;
  /** Until nothing is left to ask for. */
  #asking: Promise<void> | undefined;
  /** How often all was asked for again: an answer asked for before is of no use. */
  #generation = 0;

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
  }

  /** The paper of `citekey`; nothing while it is asked for. */
  of(citekey: string): LibraryItemView | null | undefined {
    const key = citekey.toLowerCase();
    const paper = this.#known.get(key);
    if (paper === undefined && !this.#inFlight.has(key)) void this.#ask([key]);
    return paper;
  }

  /** Asks again for all that is known; over once it is answered. */
  refresh(): Promise<void> {
    this.#generation += 1;
    return this.#ask([...this.#known.keys(), ...this.#inFlight]);
  }

  /** Follows what may have changed who sees which paper, until what it answers is called. */
  follow(): () => void {
    const stopSelf = this.#workspace.backend.watchSelf((change) => {
      const isMine = change.kind === 'workspaceRole' && change.userId === this.#workspace.me?.id;
      if (isMine || change.kind === 'resync') void this.refresh();
    });
    const stopSeen = on(document, 'visibilitychange', () => {
      if (document.visibilityState === 'visible') void this.refresh();
    });
    return () => {
      stopSelf();
      stopSeen();
    };
  }

  #ask(keys: Iterable<string>): Promise<void> {
    for (const key of keys) this.#pending.add(key);
    this.#asking ??= this.#drain();
    return this.#asking;
  }

  async #drain(): Promise<void> {
    // The references drawn in one turn are asked for together.
    await Promise.resolve();
    while (this.#pending.size > 0) await this.#next();
    this.#asking = undefined;
  }

  async #next(): Promise<void> {
    const keys = [...this.#pending];
    this.#inFlight = this.#pending;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- as `#pending`
    this.#pending = new Set();
    const generation = this.#generation;
    const { backend, info } = this.#workspace;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- answers on their way to `#known`
    const found = new Map<string, LibraryItemView | null>();
    try {
      const library = info && (await backend.library?.());
      for (let at = 0; library && at < keys.length; at += KEYS_AT_ONCE) {
        const asked = keys.slice(at, at + KEYS_AT_ONCE);
        const { citations } = await library.resolveCitekeys(info.id, asked);
        for (const { key, item } of citations) found.set(key.toLowerCase(), item);
      }
    } catch (error) {
      // Told once; the papers not answered show as unseen until they are asked for again.
      this.#workspace.report('load', error);
    }
    if (generation === this.#generation) {
      for (const key of keys) this.#known.set(key, found.get(key) ?? null);
    }
    this.#inFlight = NONE;
  }
}

/** A paper's authors and year, as a line under its title. */
export function bylineOf(paper: Pick<LibraryItemView, 'authors' | 'year'>): string {
  const [first, ...others] = paper.authors ?? [];
  const author = first && (first.family ?? first.literal ?? first.given);
  const authors = author && (others.length > 0 ? `${author} et al.` : author);
  return [authors, paper.year].filter(Boolean).join(' · ');
}

/** Until it is known how each reference among `items` is titled; fails where that was not answered. */
export async function titlesKnown(
  items: readonly CanvasItem[],
  papers: CitedPapers,
  workspace: Workspace,
): Promise<void> {
  const titles = referenceTitles(workspace);
  const ids = items.flatMap((item) =>
    item.kind === 'reference' && item.targetKind !== 'paper' ? [item.targetId] : [],
  );
  await Promise.all([papers.refresh(), ...ids.map((id) => titles.seen(id))]);
  if (ids.some((id) => titles.isUnanswered(id) || titles.of(id) === undefined)) {
    throw new Error('how the references of the canvas are titled was not answered');
  }
}

/**
 * What a reference is titled for its reader, who may be told that they cannot see what it
 * names; nothing while that is asked for.
 */
export function titleOfReference(
  { targetKind, targetId }: Extract<CanvasItem, { kind: 'reference' }>,
  papers: CitedPapers,
  workspace: Workspace,
): string | undefined {
  const named =
    targetKind === 'paper' ? papers.of(targetId) : referenceTitles(workspace).of(targetId);
  if (named === undefined) return undefined;
  if (named && 'libraryId' in named) return named.title ?? named.citekey ?? targetId;
  if (named?.kind === 'page') return named.title || m['KanbanCard.untitled']();
  return m.canvas_reference_unseen();
}
