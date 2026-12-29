/** What a flashcard's fields hold while it is written, and why they make no card yet. */
import { FSRS } from '$lib/api/contract-bounds.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { clozeIndicesOf } from '$lib/logic/fsrs-cloze.ts';
import type { FsrsCardKind } from '$lib/state/fsrs-types.ts';

export interface CardDraft {
  readonly cardKind: FsrsCardKind;
  /** The deletion a cloze card asks for, which its front has to have. */
  readonly clozeIndex: number;
  readonly front: string;
  readonly back: string;
  readonly tags: readonly string[];
}

/** The tags written as `#calculus, midterm`, each once. */
export function readTags(raw: string): string[] {
  const tags = raw
    .split(/[\s,]+/)
    .map((tag) => tag.replace(/^#/, ''))
    .filter(Boolean);
  return [...new Set(tags)];
}

/** Why the server would refuse `draft`, in the reader's words; `undefined` for a card. */
export function draftProblem(draft: CardDraft): string | undefined {
  if (draft.front.trim() === '') return m.fsrs_create_error_front();
  if (draft.cardKind === 'cloze' && !clozeIndicesOf(draft.front).includes(draft.clozeIndex)) {
    return m.fsrs_create_error_cloze({ syntax: `{{c${String(draft.clozeIndex)}::…}}` });
  }
  if (draft.cardKind === 'qa' && draft.back.trim() === '') return m.fsrs_create_error_back();
  const long = draft.tags.some((tag) => Array.from(tag).length > FSRS.tagMaxChars);
  if (long || draft.tags.length > FSRS.maxTags) {
    return m.fsrs_edit_error_tags({ most: FSRS.maxTags, chars: FSRS.tagMaxChars });
  }
  return undefined;
}
