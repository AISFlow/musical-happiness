/** What a flashcard's fields hold while it is written, and why they make no card yet. */
import { FSRS } from '$lib/api/contract-bounds.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { clozeIndicesOf } from '$lib/logic/fsrs-cloze.ts';
import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';

/** What is sent of a card: all of it for a new one, and what was changed of one there is. */
export interface CardDraft {
  readonly cardKind: FsrsCardKind;
  /** The deletion a cloze card asks for, which its front has to have. */
  readonly clozeIndex: number;
  readonly front?: string;
  readonly back?: string;
  readonly tags?: readonly string[];
}

/** Control characters the server takes in no text: all but the line breaks and the tab. */
const CONTROL = /[^\P{Cc}\n\r\t]/u;

/** By code points, as the server counts. */
const longer = (text: string, most: number): boolean => Array.from(text).length > most;

/** The tags written as `#calculus, midterm`, each once. */
export function readTags(raw: string): string[] {
  const tags = raw
    .split(/[\s,]+/)
    .map((tag) => tag.replace(/^#/, ''))
    .filter(Boolean);
  return [...new Set(tags)];
}

/**
 * Why the server would refuse `draft`, in the reader's words; `undefined` where it would
 * not. What is not sent is not checked: the server leaves it as it is.
 */
export function draftProblem({ cardKind, clozeIndex, ...draft }: CardDraft): string | undefined {
  const { front, back, tags = [] } = draft;
  const texts = [front ?? '', back ?? ''];
  if (front?.trim() === '') return m.fsrs_create_error_front();
  if ([...texts, ...tags].some((text) => CONTROL.test(text))) return m.fsrs_edit_error_control();
  if (texts.some((text) => longer(text, FSRS.cardTextMaxChars))) {
    return m.fsrs_edit_error_long({ most: FSRS.cardTextMaxChars });
  }
  if (cardKind === 'cloze' && front && !clozeIndicesOf(front).includes(clozeIndex)) {
    return m.fsrs_create_error_cloze({ syntax: `{{c${String(clozeIndex)}::…}}` });
  }
  if (cardKind === 'qa' && back?.trim() === '') return m.fsrs_create_error_back();
  if (tags.length > FSRS.maxTags || tags.some((tag) => longer(tag, FSRS.tagMaxChars))) {
    return m.fsrs_edit_error_tags({ most: FSRS.maxTags, chars: FSRS.tagMaxChars });
  }
  return undefined;
}
