/**
 * What the reader narrows a journal's timeline by, and the entries it leaves: a search, tags,
 * references and sealed entries, over the entries loaded, beside the month its store asks the
 * server for. One is made for each journal, so nothing picked goes along to another.
 */
import {
  filterEntries,
  indexEntry,
  narrowedFacets,
  rankedFacets,
  type EntryFilter,
  type Named,
} from '$lib/logic/journal-index.ts';
import type { JournalStore } from '$lib/state/journal.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

import { JournalBodies } from './journal-bodies.svelte.ts';

export class JournalView {
  readonly journal: JournalStore;
  readonly bodies: JournalBodies;

  query = $state('');
  sealed = $state(false);
  #tags = $state.raw<readonly Named[]>([]);
  #references = $state.raw<readonly Named[]>([]);

  readonly filter = $derived<EntryFilter>({
    query: this.query,
    sealed: this.sealed,
    tags: this.#tags,
    references: this.#references,
  });

  readonly #indexed = $derived.by(() => {
    const titles = referenceTitles(this.journal.workspace);
    return this.journal.entries.map((entry) =>
      indexEntry(entry, this.bodies.of(entry), (id) => titles.of(id)?.title.trim() || undefined),
    );
  });
  readonly #found = $derived(filterEntries(this.#indexed, this.filter));
  readonly shown = $derived(this.#found.map(({ entry }) => entry));

  /** How many ways the timeline is narrowed. */
  readonly active = $derived.by(
    () =>
      this.#tags.length +
      this.#references.length +
      [this.query.trim() !== '', this.sealed, this.journal.monthFilter !== ''].filter(Boolean)
        .length,
  );

  /** By the server's counts too: it has seen the entries that are not loaded. */
  readonly #rankedTags = $derived.by(() =>
    rankedFacets(
      this.#indexed.map(({ tags }) => tags),
      this.journal.tags.map(({ tag, count }) => ({ key: tag, label: tag, count })),
    ),
  );
  readonly #rankedReferences = $derived(
    rankedFacets(this.#indexed.map(({ references }) => references)),
  );
  readonly tagFacets = $derived(
    this.active === 0
      ? this.#rankedTags
      : narrowedFacets(
          this.#rankedTags,
          this.#found.map(({ tags }) => tags),
          this.#tags,
        ),
  );
  readonly referenceFacets = $derived(
    this.active === 0
      ? this.#rankedReferences
      : narrowedFacets(
          this.#rankedReferences,
          this.#found.map(({ references }) => references),
          this.#references,
        ),
  );

  constructor(journal: JournalStore) {
    this.journal = journal;
    this.bodies = new JournalBodies(journal);
  }

  toggleTag(tag: Named): void {
    this.#tags = toggled(this.#tags, tag);
    this.journal.setTagFilter(this.#tagToAskFor());
  }

  toggleReference(reference: Named): void {
    this.#references = toggled(this.#references, reference);
  }

  clear(): void {
    [this.query, this.sealed, this.#tags, this.#references] = ['', false, [], []];
    this.journal.clearFilters();
  }

  /**
   * The picked tag the server is asked for: one that entries not loaded have. What it
   * answers with has the tag on the entry itself; a `#tag` in a text it does not know.
   */
  #tagToAskFor(): string | undefined {
    const { tagFilter, hasMore, tags, entries } = this.journal;
    const picked = this.#tags.map(({ key }) => key);
    if (tagFilter !== undefined && picked.includes(tagFilter)) return tagFilter;
    if (tagFilter === undefined && !hasMore) return undefined;
    const isElsewhere = (tag: string): boolean => {
      const loaded = entries.filter((entry) => entry.tags.includes(tag)).length;
      return tags.some((known) => known.tag === tag && known.count > loaded);
    };
    return picked.find(isElsewhere);
  }
}

const toggled = (held: readonly Named[], one: Named): readonly Named[] =>
  held.some(({ key }) => key === one.key)
    ? held.filter(({ key }) => key !== one.key)
    : [...held, one];
