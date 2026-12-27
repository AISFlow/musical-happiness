/**
 * The drafts of one answer of the assistant as the reader goes over them: asked for,
 * changed, ticked, and made one after another. What is made leaves the list; what was not
 * ticked, and what a refusal kept from being made, stays to be changed or tried again.
 */
import type { Container } from '$lib/logic/wire.ts';
import type { AiAsk } from '$lib/state/assistant.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { answerLost, assistProblem } from './ai-problem.ts';

/** What is asked about, by a dialog that knows what to draft of it. */
export type AiDraftAsk = Omit<AiAsk, 'action'>;

/** Where what was made is: the board the cards went on, or where flashcards are reviewed. */
export type DraftDestination = Container | 'review';

/**
 * What the drafts need of the app around the document they are drawn up from. Absent, only
 * suggestions are offered. No diary has one: `AiTarget` names none.
 */
export interface AiDraftPlaces {
  readonly workspace: Workspace;
  /**
   * What the reader has picked of the body: `undefined` for nothing, and empty for what
   * holds no words, such as an image, which is not the whole body.
   */
  picked(): string | undefined;
  hrefOf(to: DraftDestination): string;
  go(to: DraftDestination): void;
}

export interface DraftRow<T> {
  readonly id: number;
  checked: boolean;
  value: T;
  /** `value` as it was drafted. */
  readonly drafted: string;
  /** What refused it, the last time it was tried. */
  refusal?: unknown;
}

/** What the last run made, and how many of those it was asked for are still in the list. */
export interface DraftsMade {
  made: number;
  left: number;
}

/**
 * Whether a refusal is of what was sent, and not of the place, the reader or the server:
 * one at `/cards` is of a workspace that holds no more flashcards.
 */
const ofTheDraft = (error: unknown): boolean =>
  isBackendError(error) &&
  [400, 409, 413, 422].includes(error.status) &&
  error.refusalAt('/cards') === undefined;

export class DraftRows<T extends object> {
  rows = $state<DraftRow<T>[]>([]);
  /** The request being answered; aborted by "Stop" and by going away. */
  asking = $state.raw<AbortController>();
  /** Whether an answer has come: with no row, the document has nothing of the kind. */
  answered = $state(false);
  truncated = $state(false);
  problem = $state('');
  /** How far a run is. */
  making = $state.raw<{ done: number; of: number }>();
  last = $state.raw<DraftsMade>();
  readonly picked = $derived(this.rows.filter((row) => row.checked));
  readonly #workspace: Workspace;
  readonly #workspaceId: string;
  #over = false;

  constructor(workspace: Workspace, workspaceId: string) {
    this.#workspace = workspace;
    this.#workspaceId = workspaceId;
  }

  stop(): void {
    this.asking?.abort();
    this.asking = undefined;
  }

  /** The dialog goes: nothing more is asked, and no draft after the one being made is made. */
  dispose(): void {
    this.#over = true;
    this.stop();
  }

  /** Whether closing would lose more than what another ask drafts again. */
  holds(): boolean {
    return (
      this.making !== undefined ||
      this.rows.some(
        (row) => row.refusal !== undefined || JSON.stringify(row.value) !== row.drafted,
      )
    );
  }

  pickAll(checked: boolean): void {
    for (const row of this.rows) row.checked = checked;
  }

  /** Asks for drafts, in place of those there are. */
  async ask(
    read: (signal: AbortSignal) => Promise<{ items: readonly T[]; truncated: boolean }>,
  ): Promise<void> {
    if (this.making) return;
    this.stop();
    const control = new AbortController();
    this.asking = control;
    this.problem = '';
    this.last = undefined;
    try {
      const { items, truncated } = await read(control.signal);
      if (this.asking !== control) return;
      this.rows = items.map((value, id) => {
        return { id, checked: true, value, drafted: JSON.stringify(value) };
      });
      this.truncated = truncated;
      this.answered = true;
    } catch (error) {
      if (this.asking === control) this.problem = assistProblem(error);
    } finally {
      if (this.asking === control) this.asking = undefined;
    }
  }

  /**
   * Makes what is ticked with `write`, one after another. One that is refused for what it
   * says stays with the reason, and the next is tried; after a refusal of the place, the
   * plan or the server the rest is not sent, as it would be refused too. One no answer came
   * to may have been made: it is unticked, so that it is not made twice unasked.
   */
  async make(write: (value: T) => Promise<unknown>): Promise<void> {
    const picked = this.picked;
    if (this.making || picked.length === 0) return;
    let made = 0;
    this.last = undefined;
    this.making = { done: 0, of: picked.length };
    for (const row of picked) {
      if (this.#left()) break;
      row.refusal = undefined;
      try {
        await write({ ...row.value });
        made += 1;
        this.rows = this.rows.filter((one) => one.id !== row.id);
        this.making = { done: made, of: picked.length };
      } catch (error) {
        if (this.#workspace.ends(error)) break;
        row.refusal = error;
        if (answerLost(error)) row.checked = false;
        if (!ofTheDraft(error)) break;
      }
    }
    this.making = undefined;
    this.last = { made, left: picked.length - made };
  }

  /** Whether the dialog, or the workspace it is for, was left: nothing more is written. */
  #left(): boolean {
    const { entered, info } = this.#workspace;
    return this.#over || entered !== 'ready' || info?.id !== this.#workspaceId;
  }
}
