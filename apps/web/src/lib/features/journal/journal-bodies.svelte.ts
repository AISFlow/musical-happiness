/**
 * What the texts of a journal's loaded entries name (`#tags`, `[[references]]`), read in the
 * background a few at a time: the timeline's rows carry the start of a text, not all of it.
 * Only what an entry names is kept, and it is read again once the entry has changed.
 */
import { tick } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';

import { mentionsIn, type Mentions } from '$lib/logic/journal-index.ts';
import type { JournalEntrySummary } from '$lib/state/journal-types.ts';
import type { JournalStore } from '$lib/state/journal.svelte.ts';
import { isBackendError } from '$lib/state/problems.ts';

/** How many texts are asked for at once, beside what else the page reads. */
export const TEXTS_AT_ONCE = 5;

interface Read {
  readonly mentions: Mentions | undefined;
  /** The state of the entry it was read in. */
  readonly updatedAt: number;
}

/** An entry taken away while it was read: its row goes too, and it is no failure. */
const isGone = (error: unknown): boolean =>
  isBackendError(error) && (error.status === 404 || error.status === 403);

export class JournalBodies {
  readonly #journal: JournalStore;
  readonly #read = new SvelteMap<string, Read>();
  /** When an entry whose text could not be read had last changed: asked again after `retry`, or a change. */
  readonly #failed = new SvelteMap<string, number>();
  /** Someone sees what is read. */
  #isWanted = false;
  /** Texts are being asked for: who comes back meanwhile waits for those, and asks for no more. */
  #isAsking = false;

  /** The open entry's text, which its own store keeps fresh; none while that has not come, or did not. */
  readonly #open = $derived.by(() => {
    const open = this.#journal.openEntry;
    if (open?.status !== 'ready' || open.missing) return undefined;
    return { id: open.entryId, mentions: mentionsIn(open.body?.content ?? []) };
  });

  readonly #unread = $derived.by(() =>
    this.#journal.entries.filter(
      ({ id, hasBody, updatedAt }) =>
        hasBody && id !== this.#open?.id && (this.#read.get(id)?.updatedAt ?? -1) < updatedAt,
    ),
  );
  readonly #waiting = $derived.by(() =>
    this.#unread.filter(({ id, updatedAt }) => this.#failed.get(id) !== updatedAt),
  );
  /** Every text is read as it is now. */
  readonly isDone = $derived(this.#unread.length === 0);
  readonly reading = $derived(this.#waiting.length > 0);
  /** Texts could not be read: the others are all the same. */
  readonly failed = $derived(this.#unread.length > this.#waiting.length);

  constructor(journal: JournalStore) {
    this.#journal = journal;
  }

  /** What an entry's text names, as it was last read; nothing until it has been. */
  of({ id, hasBody }: JournalEntrySummary): Mentions | undefined {
    if (this.#open?.id === id) return this.#open.mentions;
    return hasBody ? this.#read.get(id)?.mentions : undefined;
  }

  retry(): void {
    this.#failed.clear();
  }

  /** Reads the texts that wait, until none does or the answer is called. */
  follow(): () => void {
    this.#isWanted = true;
    if (!this.#isAsking) void this.#readWaiting();
    return () => {
      this.#isWanted = false;
    };
  }

  async #readWaiting(): Promise<void> {
    this.#isAsking = true;
    while (this.#isWanted && this.reading) {
      const asked = this.#waiting.slice(0, TEXTS_AT_ONCE);
      const answers = await Promise.allSettled(asked.map((entry) => this.#readOne(entry)));
      for (const [index, { id, updatedAt }] of asked.entries()) {
        const answer = answers[index];
        if (answer?.status === 'fulfilled') {
          this.#read.set(id, answer.value);
          continue;
        }
        this.#failed.set(id, updatedAt);
        this.#tell(answer?.reason);
      }
      // Who follows has heard by then that nothing waits, and asks anew for what changes later.
      await tick();
    }
    this.#isAsking = false;
  }

  /** What is no matter of trying again: a session that is over signs out, and a fault of ours is logged. */
  #tell(error: unknown): void {
    if (!isBackendError(error)) console.error(error);
    else if (error.status === 401) this.#journal.workspace.report('load', error);
  }

  async #readOne({ id, updatedAt }: JournalEntrySummary): Promise<Read> {
    try {
      const api = await this.#journal.api();
      const detail = await api.getEntry(this.#journal.journalId, id);
      const mentions = mentionsIn(detail.body?.content ?? []);
      return { mentions, updatedAt: Math.max(updatedAt, detail.updatedAt) };
    } catch (error) {
      if (isGone(error)) return { mentions: undefined, updatedAt };
      throw error;
    }
  }
}
