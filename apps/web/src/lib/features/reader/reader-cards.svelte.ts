/**
 * The flashcards drafted of an article's highlights as the reader goes over them: changed,
 * ticked, and made one after another. What is made leaves the list; what a refusal kept from
 * being made stays as it was written, to be changed or tried again.
 */
import { FSRS } from '$lib/api/contract-bounds.ts';
import { clozeIndicesOf } from '$lib/logic/fsrs-cloze.ts';
import type { CardText } from '$lib/logic/reader-flashcards.ts';
import type { FsrsSourceAnchor } from '$lib/state/fsrs-types.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { stillIn } from './reader-place.ts';
import { answerLost } from './reader-problem.ts';

export const CARD_KINDS = ['qa', 'cloze'] as const;
export type CardKind = (typeof CARD_KINDS)[number];

export interface CardDraft {
  /** The highlight it is of. */
  readonly id: string;
  /** The card as each kind asks it: what was changed in one is kept while the other is shown. */
  readonly texts: Record<CardKind, CardText>;
  readonly source: FsrsSourceAnchor;
  /** Whether the reader has a card of the highlight already: it is not picked, and may be. */
  readonly had: boolean;
}

interface CardRow extends CardDraft {
  checked: boolean;
  /** Tried, the server had a card of the highlight already: what is written here was not kept. */
  kept?: boolean;
  /** `texts` as they were drafted. */
  readonly drafted: string;
  /** What refused it, the last time it was tried. */
  refusal?: unknown;
}

/**
 * What keeps a card from being made as it stands. The card of a highlight is reviewed by its
 * first deletion, `c1`, whatever others are written in it.
 */
export function wrongOf(
  kind: CardKind,
  { front, back }: CardText,
): 'front' | 'cloze' | 'back' | 'long' | undefined {
  if (front.trim() === '') return 'front';
  if ([front, back].some((side) => side.trim().length > FSRS.cardTextMaxChars)) return 'long';
  if (kind === 'cloze') return clozeIndicesOf(front).includes(1) ? undefined : 'cloze';
  return back.trim() === '' ? 'back' : undefined;
}

/** Whether something a card names is there no longer: its highlight, or the deck picked. */
const isGone = (error: unknown): boolean => isBackendError(error) && error.status === 404;

/** Whether a refusal is of what the card says, and not of the place, the plan or the server. */
const ofTheCard = (error: unknown): boolean =>
  isBackendError(error) && [400, 413, 422].includes(error.status) && !error.refusalAt('/cards');

export class CardDrafts {
  rows = $state<CardRow[]>([]);
  kind = $state<CardKind>('qa');
  making = $state(false);
  /** How many were made since the dialog opened. */
  made = $state(0);
  /** Those of highlights without a card: what "all" picks. */
  readonly fresh = $derived.by(() => this.rows.filter(({ had, kept }) => !had && !kept));
  readonly picked = $derived.by(() => this.rows.filter(({ checked }) => checked));
  readonly ready = $derived.by(
    () =>
      this.picked.length > 0 &&
      this.picked.every(({ texts }) => wrongOf(this.kind, texts[this.kind]) === undefined),
  );
  readonly #workspace: Workspace;
  readonly #workspaceId: string;
  readonly #over: () => boolean;

  /** `over`: whether the dialog is; then no card after the one being made is made. */
  constructor(
    workspace: Workspace,
    workspaceId: string,
    drafts: readonly CardDraft[],
    over: () => boolean,
  ) {
    this.#workspace = workspace;
    this.#workspaceId = workspaceId;
    this.#over = over;
    this.rows = drafts.map((draft) => {
      return { ...draft, checked: !draft.had, drafted: JSON.stringify(draft.texts) };
    });
  }

  /** Whether closing would lose what was written or refused. */
  holds(): boolean {
    return (
      this.making ||
      this.rows.some(
        ({ refusal, texts, drafted }) => refusal !== undefined || JSON.stringify(texts) !== drafted,
      )
    );
  }

  /**
   * Makes the ticked cards with `write`, which answers false where the highlight had one, and
   * says whether all were made. After a refusal of the place, the plan or the server the rest
   * is not sent, as it would be refused too. One no answer came to may have been made, and one
   * whose highlight is gone never can be: they are unticked, not to be tried again unasked.
   * With a deck picked (`inDeck`) it may be the deck that is gone, which the rest would name too.
   */
  async make(
    write: (kind: CardKind, card: CardDraft) => Promise<boolean>,
    inDeck: boolean,
  ): Promise<boolean> {
    const [kind, picked] = [this.kind, this.picked];
    if (this.making || !this.ready) return false;
    this.making = true;
    let left = picked.length;
    for (const row of picked) {
      if (this.#over() || !stillIn(this.#workspace, this.#workspaceId)) break;
      row.refusal = undefined;
      try {
        if (await write(kind, $state.snapshot(row))) {
          this.rows = this.rows.filter(({ id }) => id !== row.id);
          this.made += 1;
          left -= 1;
        } else {
          [row.kept, row.checked] = [true, false];
        }
      } catch (error) {
        if (this.#workspace.ends(error)) break;
        row.refusal = error;
        if (answerLost(error) || isGone(error)) row.checked = false;
        if (!ofTheCard(error) && (inDeck || !isGone(error))) break;
      }
    }
    this.making = false;
    return left === 0;
  }
}
