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
import { CARD_BATCH_LIMIT } from '$lib/state/backend.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { MyWorkStore } from './my-work-store.svelte.ts';
import type { MyWorkView } from './my-work-view.svelte.ts';

export interface TriageRun {
  /** Cards there was something to change of, and how many of them are answered. */
  readonly total: number;
  readonly answered: number;
  /** Cards that are as asked now. */
  readonly updated: number;
  readonly failed: number;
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

  /** Lets go of what the list has no more; called from an effect, which follows the list. */
  keepShown(): void {
    if (this.run) return;
    const { items } = this.#view;
    untrack(() => {
      const kept = items.map(({ card }) => card.id).filter((id) => this.has(id));
      for (const id of [...this.#chosen]) if (!kept.includes(id)) this.#chosen.delete(id);
    });
  }

  /** Does `action` to every card chosen, and tells what came of it; nothing while one is under way. */
  async apply(action: BatchAction): Promise<TriageRun | undefined> {
    const items = this.#view.shown.filter(({ card }) => this.has(card.id));
    if (this.run || items.length === 0) return undefined;
    const { changes, settled, skipped } = planBatch(items, action, this.#reader);
    let run: TriageRun = {
      total: changes.length,
      answered: 0,
      updated: settled.length,
      failed: 0,
      skipped: skipped.length,
    };
    this.run = run;
    for (const id of settled) this.#chosen.delete(id);
    await this.#store.changeAll(changes, (cardId, saved) => {
      if (saved) this.#chosen.delete(cardId);
      const { answered, updated, failed } = run;
      run = {
        ...run,
        answered: answered + 1,
        updated: updated + Number(saved),
        failed: failed + Number(!saved),
      };
      this.run = run;
    });
    this.run = undefined;
    return run;
  }

  get #reader(): { me: string; timeZone: string } {
    return { me: this.#workspace.me?.id ?? '', timeZone: this.#workspace.regional.timeZone };
  }
}
