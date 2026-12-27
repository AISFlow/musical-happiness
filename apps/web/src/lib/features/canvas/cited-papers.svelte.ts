/**
 * The papers the references of a canvas name, by citation key, as the reader
 * may see them (`resolveCitekeys`): the keys asked for in one turn are asked
 * together. A key of a paper the reader does not see, one that names none, and
 * every key where the reader has no library (a public link) are `null`.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { LibraryItemView } from '$lib/state/library-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

/** How many keys the server resolves at once. */
const KEYS_AT_ONCE = 50;

export class CitedPapers {
  readonly #workspace: Workspace;
  readonly #known = new SvelteMap<string, LibraryItemView | null>();
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- requests made, never rendered
  readonly #asking = new Set<string>();

  constructor(workspace: Workspace) {
    this.#workspace = workspace;
  }

  /** The paper of `key`; nothing while it is asked for. */
  of(key: string): LibraryItemView | null | undefined {
    if (!this.#known.has(key) && !this.#asking.has(key)) {
      if (this.#asking.size === 0) queueMicrotask(() => void this.#ask());
      this.#asking.add(key);
    }
    return this.#known.get(key);
  }

  async #ask(): Promise<void> {
    const keys = [...this.#asking];
    const { backend, info } = this.#workspace;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- answers on their way to `#known`
    const found = new Map<string, LibraryItemView | null>();
    try {
      const library = info && (await backend.library?.());
      for (let at = 0; library && at < keys.length; at += KEYS_AT_ONCE) {
        const asked = keys.slice(at, at + KEYS_AT_ONCE);
        const { citations } = await library.resolveCitekeys(info.id, asked);
        for (const { key, item } of citations) found.set(key, item);
      }
    } catch (error) {
      // Told once; the papers show as unseen until the canvas is opened again.
      this.#workspace.report('load', error);
    }
    for (const key of keys) {
      this.#known.set(key, found.get(key) ?? null);
      this.#asking.delete(key);
    }
  }
}

/** A paper's authors and year, as a line under its title. */
export function bylineOf(paper: Pick<LibraryItemView, 'authors' | 'year'>): string {
  const [first, ...others] = paper.authors ?? [];
  const author = first && (first.family ?? first.literal ?? first.given);
  const authors = author && (others.length > 0 ? `${author} et al.` : author);
  return [authors, paper.year].filter(Boolean).join(' · ');
}
