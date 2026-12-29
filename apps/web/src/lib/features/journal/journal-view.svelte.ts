/**
 * What the reader narrows a journal's timeline by, and the entries it leaves: a search, tags,
 * references and sealed entries, over the entries loaded, beside the month its store asks the
 * server for. The server is not asked for a tag: it knows those on an entry and none that a text
 * only writes, so its answer would take entries away that a chip has counted. One view is made
 * for each journal, so nothing picked goes along to another.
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

  readonly #left = new AbortController();
  /** Ends what is done for the view once it is left. */
  readonly signal = this.#left.signal;

  /** A file of the entries is being made, whether or not the drawer that asked for it is open. */
  saving = $state(false);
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

  /** The titles of what the texts link to, by which a reference finds it: still asked for, or unanswered. */
  readonly #titles = $derived.by(() => {
    const titles = referenceTitles(this.journal.workspace);
    const ids = this.journal.entries.flatMap((entry) => this.bodies.of(entry)?.ids ?? []);
    return {
      reading: ids.some((id) => titles.of(id) === undefined),
      unanswered: ids.filter((id) => titles.isUnanswered(id)),
    };
  });

  /** The entries shown are those of the filter: none of another month, and none still to be found. */
  readonly isSettled = $derived.by(() => {
    const { query, tags, references } = this.filter;
    const readsTexts = query.trim() !== '' || tags.length + references.length > 0;
    const { reading, unanswered } = this.#titles;
    return (
      this.journal.entriesStatus === 'ready' &&
      (this.bodies.isDone || !readsTexts) &&
      ((!reading && unanswered.length === 0) || references.length === 0)
    );
  });
  /** What the entries are found by is still on its way. */
  readonly reading = $derived.by(() => this.bodies.reading || this.#titles.reading);
  /** Something could not be read: texts, titles they link to, or the entries themselves. */
  readonly failed = $derived.by(
    () =>
      this.bodies.failed ||
      this.#titles.unanswered.length > 0 ||
      this.journal.entriesStatus === 'failed',
  );

  readonly #rankedTags = $derived(rankedFacets(this.#indexed.map(({ tags }) => tags)));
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
  }

  toggleReference(reference: Named): void {
    this.#references = toggled(this.#references, reference);
  }

  clear(): void {
    [this.query, this.sealed, this.#tags, this.#references] = ['', false, [], []];
    this.journal.clearFilters();
  }

  /** Reads again what could not be read. */
  retry(): void {
    this.bodies.retry();
    const titles = referenceTitles(this.journal.workspace);
    for (const id of this.#titles.unanswered) void titles.seen(id);
    if (this.journal.entriesStatus === 'failed') void this.journal.reloadEntries();
  }

  /** Its screen is gone: a file still being made is not saved. */
  leave(): void {
    this.#left.abort();
  }
}

const toggled = (held: readonly Named[], one: Named): readonly Named[] =>
  held.some(({ key }) => key === one.key)
    ? held.filter(({ key }) => key !== one.key)
    : [...held, one];
