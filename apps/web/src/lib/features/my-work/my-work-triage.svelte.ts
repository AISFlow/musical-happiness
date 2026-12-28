/**
 * The cards of the reader's work chosen together, and the action on all of them. Those it
 * changed are let go of; those that were refused stay chosen, for the same press to try them
 * again and no others.
 *
 * A card that leaves the list (another lens, a day looked at, a reading) leaves the choice, and
 * does not come back chosen with it. While an action is under way it may well: done, a card is
 * gone from the list at once, and is back if that fails.
 */
import { untrack } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';

import { planBatch, type BatchAction } from '$lib/logic/my-work-batch.ts';
import type { WorkItem } from '$lib/logic/my-work.ts';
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
    if (this.#chosen.delete(cardId)) return true;
    if (this.#chosen.size >= CARD_BATCH_LIMIT) return false;
    this.#chosen.add(cardId);
    return true;
  }

  /** Chooses the cards of the list from its top; false where not all of them may be. */
  chooseShown(): boolean {
    this.clear();
    const { shown } = this.#view;
    for (const { card } of shown) {
      if (this.#chosen.size < CARD_BATCH_LIMIT) this.#chosen.add(card.id);
    }
    return shown.every(({ card }) => this.has(card.id));
  }

  /** Lets all go; not while an action is under way, which leaves the refused chosen. */
  clear(): void {
    if (!this.run) this.#chosen.clear();
  }

  /** Lets go of what the list has no more; called from an effect too, which follows the list. */
  keepShown(): void {
    if (this.run) return;
    const { items } = this.#view;
    untrack(() => {
      const kept = items.map(({ card }) => card.id).filter((id) => this.has(id));
      for (const id of [...this.#chosen]) if (!kept.includes(id)) this.#chosen.delete(id);
    });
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
    this.run = undefined;
    this.keepShown();
    const kept = failed.filter((id) => this.has(id)).length;
    return { updated, failed: failed.length, kept, skipped: skipped.length };
  }

  get #reader(): { me: string; timeZone: string } {
    return { me: this.#workspace.me?.id ?? '', timeZone: this.#workspace.regional.timeZone };
  }
}
