/**
 * The cards of the reader's work chosen together, and the action on all of them. Those it
 * changed are let go of; those that were refused stay chosen, for the same press to try them
 * again and no others.
 *
 * A card that leaves the list (another lens, a day looked at, a reading) leaves the choice, and
 * does not come back chosen with it. While an action is under way the choice stands: done, a card
 * is gone from the list at once, and is back if that fails.
 *
 * A card that repeats may have been done though no answer said so, and stand at its next day once
 * its board is read, then or at a later refresh. It leaves the choice too, as the same press would
 * do that day as well.
 */
import { untrack } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';

import { planBatch, type BatchAction } from '$lib/logic/my-work-batch.ts';
import type { WorkItem } from '$lib/logic/my-work.ts';
import { cardRecurrence, type Card } from '$lib/logic/wire.ts';
import { CARD_BATCH_LIMIT } from '$lib/state/backend.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { MyWorkStore } from './my-work-store.svelte.ts';
import type { MyWorkView } from './my-work-view.svelte.ts';

/** Cards there is something to change of, and how many of them are answered. */
export interface TriageRun {
  readonly total: number;
  readonly answered: number;
}

/** How many cards are as asked now, how many are not, and how many of those are chosen still. */
export interface TriageOutcome {
  readonly updated: number;
  readonly failed: number;
  readonly kept: number;
  readonly skipped: number;
}

export class WorkTriage {
  readonly #workspace: Workspace;
  readonly #store: MyWorkStore;
  readonly #view: MyWorkView;
  readonly #chosen = new SvelteSet<string>();
  /** When each card last sent to be done had been changed, unless it was chosen anew since. */
  #sent: Readonly<Record<string, Card['updatedAt'] | undefined>> = {};
  /** The action under way. */
  run = $state.raw<TriageRun | undefined>();

  readonly count = $derived(this.#chosen.size);

  constructor(workspace: Workspace, store: MyWorkStore, view: MyWorkView) {
    this.#workspace = workspace;
    this.#store = store;
    this.#view = view;
  }

  has(cardId: string): boolean {
    return this.#chosen.has(cardId);
  }

  /** Takes a card in, or out when it was in; false where no more may be chosen. */
  toggle(cardId: string): boolean {
    if (this.run) return true;
    if (this.#chosen.delete(cardId)) return true;
    if (this.#chosen.size >= CARD_BATCH_LIMIT) return false;
    this.#chosen.add(cardId);
    this.#sent = { ...this.#sent, [cardId]: undefined };
    return true;
  }

  /** Chooses the cards of the list from its top; false where not all of them may be. */
  chooseShown(): boolean {
    if (this.run) return true;
    const { shown } = this.#view;
    this.clear();
    for (const { card } of shown.slice(0, CARD_BATCH_LIMIT)) this.#chosen.add(card.id);
    return shown.length <= CARD_BATCH_LIMIT;
  }

  clear(): void {
    if (this.run) return;
    this.#chosen.clear();
    this.#sent = {};
  }

  /** Lets go of what the list has no more, or has at its next day; an effect calls it as well. */
  keepShown(): void {
    if (this.run) return;
    const { items } = this.#view;
    untrack(() => {
      const chosen = items.filter(({ card }) => this.has(card.id) && !this.#hasMovedOn(card));
      const kept = chosen.map(({ card }) => card.id);
      for (const id of [...this.#chosen]) if (!kept.includes(id)) this.#chosen.delete(id);
    });
  }

  #hasMovedOn(card: Card): boolean {
    const sent = this.#sent[card.id];
    return sent !== undefined && card.updatedAt > sent && cardRecurrence(card) !== undefined;
  }

  /** Does `action` to every card chosen, and tells what came of it; nothing while one is under way. */
  async apply(action: BatchAction): Promise<TriageOutcome | undefined> {
    const items = this.#view.shown.filter(({ card }) => this.has(card.id));
    if (this.run || items.length === 0) return undefined;
    // One with a change on its way takes no other, and may yet be other than it is shown.
    const isSaving = ({ card }: WorkItem): boolean => this.#store.saving.has(card.id);
    const failed = items.filter(isSaving).map(({ card }) => card.id);
    const free = items.filter((item) => !isSaving(item));
    const { changes, settled, skipped } = planBatch(free, action, this.#reader);
    let updated = settled.length;
    let answered = 0;
    const total = changes.length;
    this.run = { total, answered };
    for (const id of settled) this.#chosen.delete(id);
    await this.#store.changeAll(changes, (cardId, saved) => {
      if (saved) {
        this.#chosen.delete(cardId);
        updated += 1;
      } else failed.push(cardId);
      answered += 1;
      this.run = { total, answered };
    });
    if (action.kind === 'done') {
      this.#sent = Object.fromEntries(
        changes.map(({ item: { card } }) => [card.id, card.updatedAt]),
      );
    }
    this.run = undefined;
    this.keepShown();
    const kept = failed.filter((id) => this.has(id)).length;
    return { updated, failed: failed.length, kept, skipped: skipped.length };
  }

  get #reader(): { me: string; timeZone: string } {
    return { me: this.#workspace.me?.id ?? '', timeZone: this.#workspace.regional.timeZone };
  }
}
