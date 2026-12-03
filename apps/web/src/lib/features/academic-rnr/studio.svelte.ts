/**
 * What the R&R studio holds for a board while the page is open: the letter
 * read and its items as the reader corrects them, the letter's particulars,
 * which items the matrix shows, and the bodies of the board's R&R cards as
 * last read. Kept by board (`studioFor`), so that closing the studio and
 * opening it again finds them as they were; nothing of it is saved.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import { getLocale } from '$lib/i18n/paraglide/runtime.js';
import type { BoardStore } from '$lib/state/index.ts';
import { readRnrBodies } from '$lib/state/rnr-board.ts';

import { NO_BODIES, type EntryFilter } from './coverage.ts';
import type { LetterMeta } from './export/letter.ts';
import { mergeUp, numbered, splitAt, titleOf, type ItemPatch, type RnrItem } from './model.ts';
import { readDecisionLetter } from './parse/decision-letter.ts';
import { readLetterFile, type LetterFileProblem } from './parse/letter-file.ts';
import { SAMPLE_LETTER } from './parse/sample.ts';

export type StudioTab = 'import' | 'matrix' | 'letter';

export class RnrStudio {
  tab = $state<StudioTab>('import');
  /** The letter as pasted or read from a file. */
  text = $state('');
  items = $state.raw<RnrItem[]>([]);
  /** Paragraphs the last reading passed over (greetings, summaries). */
  passedOver = $state(0);
  /** The last reading was cut short (too long a letter, too many items). */
  cut = $state(false);
  /** Whether a letter was read and gave nothing. */
  nothing = $state(false);
  fileProblem = $state<LetterFileProblem | undefined>();
  meta = $state<LetterMeta>({
    journal: '',
    manuscriptId: '',
    manuscriptTitle: '',
    round: 1,
    opening: '',
    language: getLocale() === 'ko' ? 'ko' : 'en',
  });
  filter = $state<EntryFilter>('all');
  /** The bodies of the board's R&R cards as last read, by card. */
  bodies = $state.raw<ReadonlyMap<string, DocNode | null>>(NO_BODIES);
  readingBodies = $state(false);

  /** Readings of files begun: only the latest one's letter is taken. */
  #fileReadings = 0;
  /** Readings of bodies begun: only the latest one's bodies are kept. */
  #bodyReadings = 0;

  /** Reads `text` as a decision letter; its items replace those shown. */
  read(text: string): void {
    this.#fileReadings += 1;
    this.fileProblem = undefined;
    this.text = text;
    const read = readDecisionLetter(text);
    this.items = read.items;
    this.passedOver = read.passedOver;
    this.cut = read.cut;
    this.nothing = text.trim() !== '' && read.items.length === 0;
  }

  useSample(): void {
    this.read(SAMPLE_LETTER);
  }

  /** Reads a letter chosen as a file; one chosen after it wins. */
  async readFile(file: File): Promise<void> {
    this.#fileReadings += 1;
    const ticket = this.#fileReadings;
    this.fileProblem = undefined;
    const read = await readLetterFile(file);
    if (ticket !== this.#fileReadings) return;
    if (!read.ok) {
      this.fileProblem = read.problem;
      return;
    }
    this.read(read.text);
  }

  /** Where the item of `key` is among the items; -1 where it is not. */
  #at(key: string): number {
    return this.items.findIndex((item) => item.key === key);
  }

  /** Changes the item of `key`: its source or severity, or its title. */
  change(key: string, patch: ItemPatch): void {
    this.items = numbered(
      this.items.map((item) => (item.key === key ? { ...item, ...patch } : item)),
    );
  }

  /** Joins the item of `key` to the one before it (of its source). */
  merge(key: string): void {
    this.items = numbered(mergeUp(this.items, this.#at(key)));
  }

  split(key: string): void {
    this.items = numbered(splitAt(this.items, this.#at(key)));
  }

  drop(key: string): void {
    this.items = numbered(this.items.filter((item) => item.key !== key));
  }

  /** Keeps the items of `keys` alone: those not added to the board yet. */
  keep(keys: ReadonlySet<string>): void {
    this.items = numbered(this.items.filter((item) => keys.has(item.key)));
  }

  /** Gives every item its title from its comment again. */
  retitle(): void {
    this.items = this.items.map((item) => ({ ...item, title: titleOf(item.comment) }));
  }

  clear(): void {
    this.#fileReadings += 1;
    this.text = '';
    this.items = [];
    this.passedOver = 0;
    this.cut = false;
    this.nothing = false;
    this.fileProblem = undefined;
  }

  /**
   * Reads the bodies of `cardIds` on `board` (an open card's body settled
   * first, so that what was just typed is read); a reading begun after it,
   * or the studio closed (`stop`), leaves what it reads unkept.
   */
  async readBodies(board: BoardStore, cardIds: readonly string[]): Promise<void> {
    this.#bodyReadings += 1;
    const ticket = this.#bodyReadings;
    this.readingBodies = true;
    const stopped = (): boolean => ticket !== this.#bodyReadings;
    try {
      await board.openCard?.settleBody();
      const bodies = await readRnrBodies(board, cardIds, stopped);
      if (!stopped()) this.bodies = bodies;
    } finally {
      if (!stopped()) this.readingBodies = false;
    }
  }

  /** Lets go of any reading of bodies under way. */
  stop(): void {
    this.#bodyReadings += 1;
    this.readingBodies = false;
  }
}

const studios = new WeakMap<BoardStore, RnrStudio>();

/** The studio of `board`, made on its first opening. */
export function studioFor(board: BoardStore): RnrStudio {
  let studio = studios.get(board);
  if (!studio) {
    studio = new RnrStudio();
    studios.set(board, studio);
  }
  return studio;
}
