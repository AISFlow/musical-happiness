/**
 * How long a document in the studio is, and how long its writer means it to be.
 *
 * Its length on paper and to read is a guess from its figures (`statsOf`), said as one. The
 * goal is the reader's own, of characters or of words, and kept on this browser by reader and
 * file: under the studio's keys, so that it is forgotten with the tabs as the reader signs out
 * or the session ends (app/last-workspace.ts `forgetUnscoped`), and never of a diary or the
 * reader's own space, which have no place to keep it (studio-drafts.ts `keeps`).
 */
import { readStoredJson, writeStored } from '$lib/device-storage.ts';
import { STUDIO_KEYS } from '$lib/file-viewer/studio.ts';
import { hasText } from '$lib/logic/wiki-text-match.ts';

import type { DraftPlace } from './studio-drafts.ts';
import { characterCount, type Heading, type Stats } from './studio-outline.ts';

const PREFIX = `${STUDIO_KEYS}budget:`;

/** What an A4 page holds, spaces counted. Words fill it first in some texts, letters in others. */
export const CHARACTERS_A_PAGE = 1800;
export const WORDS_A_PAGE = 350;
/** What is read in a minute: letters read one by one, and spelled words (as editor/doc-stats.ts). */
const LETTERS_A_MINUTE = 500;
const SPELLED_A_MINUTE = 220;

/** Hangul, kana and ideographs: read by the letter, not by the word. */
const READ = String.raw`\p{Script=Hangul}\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}`;
const LETTERS = new RegExp(`[${READ}]+`, 'gu');
const SPELLED = new RegExp(
  String.raw`(?![${READ}])[\p{L}\p{N}](?:(?![${READ}])[\p{L}\p{N}\p{M}'’.,_-])*`,
  'gu',
);

export interface Length {
  /** A4 pages, whole: one at least where there is a word, none in an empty document. */
  readonly pages: number;
  /** Whole minutes to read it. */
  readonly minutes: number;
}

/** About how long a document is: the longer of what its characters and its words come to. */
export function lengthOf(stats: Stats, texts: readonly string[]): Length {
  if (stats.words === 0) return { pages: 0, minutes: 0 };
  let [letters, spelled] = [0, 0];
  for (const stored of texts) {
    const text = stored.normalize('NFC');
    for (const run of text.match(LETTERS) ?? []) letters += characterCount(run);
    spelled += text.match(SPELLED)?.length ?? 0;
  }
  return {
    pages: Math.ceil(Math.max(stats.characters / CHARACTERS_A_PAGE, stats.words / WORDS_A_PAGE)),
    minutes: Math.max(1, Math.ceil(letters / LETTERS_A_MINUTE + spelled / SPELLED_A_MINUTE)),
  };
}

export interface Section extends Heading {
  /** How much of the document it is, in whole percent: to the next heading of its level or above. */
  readonly share: number;
}

/**
 * The headings, each with how much of the document its section is, the sections under it with
 * it: a chapter of two halves is as long as both.
 */
export function sectionsOf(
  isText: boolean,
  headings: readonly Heading[],
  texts: readonly string[],
): Section[] {
  /** The characters from one heading's place to the next one's. */
  const between = (from: number, to: number | undefined): number =>
    isText
      ? characterCount((texts[0] ?? '').slice(from, to))
      : texts.slice(from, to).reduce((sum, text) => sum + characterCount(text), 0);
  const sizes: number[] = [];
  /** The sections one is in, the outermost first. */
  let around: number[] = [];
  headings.forEach((heading, index) => {
    const size = between(heading.at, headings[index + 1]?.at);
    around = around.filter((outer) => (headings[outer]?.level ?? 0) < heading.level);
    for (const outer of around) sizes[outer] = (sizes[outer] ?? 0) + size;
    around.push(index);
    sizes.push(size);
  });
  const whole = between(0, undefined);
  return headings.map((heading, index) => ({
    ...heading,
    share: whole > 0 ? Math.round(((sizes[index] ?? 0) * 100) / whole) : 0,
  }));
}

/** The sections whose heading has `query` in it, whatever its case; all of them for none. */
export function matchingSections(sections: readonly Section[], query: string): readonly Section[] {
  if (query.trim() === '') return sections;
  return sections.filter((section) => hasText(section.text, query));
}

export type BudgetUnit = 'chars' | 'words';

/** How long the document is meant to be. */
export interface Budget {
  readonly unit: BudgetUnit;
  readonly target: number;
}

/** The longest goal, in characters or words. */
export const TARGET_MAX = 10_000_000;

export const isTarget = (value: unknown): value is number =>
  Number.isInteger(value) && (value as number) >= 1 && (value as number) <= TARGET_MAX;

/** A whole number in digits, its thousands parted by commas or not at all. */
const WHOLE = /^(?:\d+|\d{1,3}(?:,\d{3})+)$/;

/**
 * The goal a reader typed (`12,000`, or in the wide digits of an input method). None where it is
 * no whole number: `1,5` and `12.000` may mean something else than their digits do.
 */
export function targetOf(typed: string): number | undefined {
  const digits = typed.normalize('NFKC').trim();
  const target = WHOLE.test(digits) ? Number(digits.replaceAll(',', '')) : undefined;
  return isTarget(target) ? target : undefined;
}

export interface BudgetProgress {
  readonly current: number;
  readonly target: number;
  /** Whole percent, never rounded up: 100 is said only of a goal that is met. */
  readonly percent: number;
  readonly remaining: number;
  readonly overBy: number;
}

export function progressOf({ unit, target }: Budget, stats: Stats): BudgetProgress {
  const current = unit === 'chars' ? stats.characters : stats.words;
  return {
    current,
    target,
    percent: Math.floor((current * 100) / target),
    remaining: Math.max(0, target - current),
    overBy: Math.max(0, current - target),
  };
}

export const budgetKey = ({ userId, containerId, fileId }: DraftPlace): string =>
  `${PREFIX}${userId}:${containerId}:${fileId}`;

/** The goal kept for a file; none where nothing readable is kept. */
export function readBudget(place: DraftPlace): Budget | undefined {
  const kept = readStoredJson(budgetKey(place));
  if (typeof kept !== 'object' || kept === null) return undefined;
  const { unit, target } = kept as Record<string, unknown>;
  return (unit === 'chars' || unit === 'words') && isTarget(target) ? { unit, target } : undefined;
}

/** Keeps the goal of a file, or forgets it; whether the browser did. */
export function keepBudget(place: DraftPlace, budget: Budget | undefined): boolean {
  return writeStored(budgetKey(place), budget ? JSON.stringify(budget) : null);
}
