/**
 * What the article open says of itself beside its text: how long it takes to read, the
 * headings a reader may jump to, and how far down the text they are.
 */
import type { Section } from '$lib/logic/reader-flashcards.ts';

import { HEADINGS, offsetOf } from './reader-markdown.ts';

/** Letters of the scripts written without spaces: Hangul, kana and Chinese characters. */
const DENSE = /[\u1100-\u11FF\u3040-\u30FF\u3130-\u318F\u4E00-\u9FFF\uAC00-\uD7AF]/g;
const WORDS_A_MINUTE = 220;
const LETTERS_A_MINUTE = 500;

/**
 * The minutes `text` takes to read, at least 1: by the server's rule for the minutes of the
 * list (`reading_minutes`, crates/server/src/app/reader/article.rs), so that both agree.
 */
export function minutesToRead(text: string): number {
  let words = 0;
  let letters = 0;
  for (const word of text.split(/\s+/)) {
    if (word === '') continue;
    const dense = word.match(DENSE)?.length ?? 0;
    if (dense === 0) words += 1;
    letters += dense;
  }
  const share = words * LETTERS_A_MINUTE + letters * WORDS_A_MINUTE;
  return Math.max(1, Math.ceil(share / (WORDS_A_MINUTE * LETTERS_A_MINUTE)));
}

/** A heading of the article: `at` counts its headings as they are drawn, blank ones too. */
export interface OutlineEntry {
  readonly at: number;
  readonly text: string;
  /** How far under the first level drawn it is: 0 to 2. */
  readonly under: number;
}

const headingsOf = (root: HTMLElement): HTMLElement[] =>
  Array.from(root.querySelectorAll<HTMLElement>(HEADINGS));

const levelOf = (heading: HTMLElement): number => Number(heading.tagName.slice(1));

export function outlineOf(root: HTMLElement): OutlineEntry[] {
  const headings = headingsOf(root);
  const first = Math.min(...headings.map(levelOf));
  return headings.flatMap((heading, at) => {
    const text = heading.textContent.replace(/\s+/g, ' ').trim();
    return text ? [{ at, text, under: levelOf(heading) - first }] : [];
  });
}

/** The headings by where they start in the text, as the offsets of a highlight count it. */
export function sectionsOf(root: HTMLElement): Section[] {
  const headings = headingsOf(root);
  return outlineOf(root).flatMap(({ at, text }) => {
    const heading = headings[at];
    const start = heading && offsetOf(root, heading, 0);
    return start === undefined ? [] : [{ start, text }];
  });
}

/**
 * Shows the heading `at` and moves the focus to it, so that what is read or tabbed to next
 * is what follows it. Looked for as it is asked: a highlight draws every heading anew.
 */
export function goToHeading(root: HTMLElement, at: number): void {
  const heading = headingsOf(root)[at];
  if (!heading) return;
  heading.tabIndex = -1;
  heading.focus({ preventScroll: true });
  const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  heading.scrollIntoView({ behavior: reduced ? 'auto' : 'smooth', block: 'start' });
}

/**
 * How much of a text that ends at `end` was read, 0 to 1, `scrolled` down in a box that
 * shows `shown` of it; undefined where the box shows all of it without scrolling.
 */
export function readingProgress(scrolled: number, shown: number, end: number): number | undefined {
  const range = end - shown;
  if (!(range > 0)) return undefined;
  return Math.min(1, Math.max(0, scrolled / range));
}
