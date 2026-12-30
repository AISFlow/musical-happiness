/**
 * How long the reader means a document open in the studio to be (studio-budget.ts). It is the
 * open document's, so that it is there again as the panel is opened again or another tab was
 * shown between. Where it is not kept on this browser (a diary, the own space, storage off or
 * full) it lasts as long as the document is open, and `kept` says so for the panel to tell.
 */
import { budgetKey, keepBudget, readBudget, type Budget } from './studio-budget.ts';
import type { DraftPlace } from './studio-drafts.ts';

export class StudioGoal {
  budget = $state.raw<Budget>();
  kept = $state(true);
  readonly #place: DraftPlace | undefined;

  /** `place` is where it is kept: none for a document nothing is kept of. */
  constructor(place: DraftPlace | undefined) {
    this.#place = place;
    if (place) this.budget = readBudget(place);
  }

  /**
   * Sets the goal, or clears it, and tells whether it did: one the browser keeps and will not
   * forget stays, as it would be back with the next opening of the document.
   */
  set(budget: Budget | undefined): boolean {
    const kept = this.#place !== undefined && keepBudget(this.#place, budget);
    if (this.#place && this.kept && !kept && !budget) return false;
    this.budget = budget;
    this.kept = kept;
    return true;
  }

  /**
   * Reads again what is kept, as the panel is opened: another tab may have changed it while
   * nothing here was listening. A goal kept nowhere but here stays.
   */
  refresh(): void {
    if (this.#place && this.kept) this.budget = readBudget(this.#place);
  }

  /** Another tab of this browser changed what is kept under `key`, or (no key) emptied it all. */
  follow(key: string | null): void {
    if (this.#place && (key === null || key === budgetKey(this.#place))) this.refresh();
  }
}
