/**
 * How the reader looks at their work: the lens, what narrows it, and for each lens its own
 * grouping and order, with the list and the counts that follow from them.
 */
import { addDays } from '$lib/logic/dates.ts';
import {
  HORIZON_DAYS,
  horizonKeyOf,
  horizonKeys,
  horizonOf,
  type HorizonKey,
} from '$lib/logic/my-work-horizon.ts';
import { workEntries, sortWork } from '$lib/logic/my-work-list.ts';
import {
  filterWork,
  inLens,
  tallyWork,
  workReader,
  type WorkGrouping,
  type WorkItem,
  type WorkLens,
  type WorkSorting,
} from '$lib/logic/my-work.ts';
import type { DeviceToday } from '$lib/state/device-today.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { MyWorkStore } from './my-work-store.svelte.ts';

interface Arrangement {
  readonly grouping: WorkGrouping;
  readonly sorting: WorkSorting;
}

const BY_DUE: Arrangement = { grouping: 'due', sorting: 'due' };

export class MyWorkView {
  readonly #workspace: Workspace;
  readonly #store: MyWorkStore;
  readonly #today: DeviceToday;

  lens = $state<WorkLens>('assigned');
  query = $state('');
  withDone = $state(false);
  #boardId = $state<string | undefined>();
  #due = $state<HorizonKey | undefined>();
  #arranged = $state.raw<Readonly<Record<WorkLens, Arrangement>>>({
    assigned: BY_DUE,
    due: BY_DUE,
    unassigned: BY_DUE,
    // One group, so that the latest done is first whatever its board.
    completed: { grouping: 'status', sorting: 'updated' },
  });

  readonly #isShown = (item: WorkItem): boolean =>
    inLens(item, this.lens, this.due === undefined ? this.reader : this.#ahead, this.withDone);
  readonly #isAhead = (item: WorkItem): boolean =>
    inLens(item, this.lens, this.#ahead, this.withDone);
  readonly #isDue = (item: WorkItem): boolean => horizonKeyOf(item, this.reader) === this.due;

  readonly reader = $derived.by(() =>
    workReader(this.#workspace.me?.id ?? '', this.#today.date, this.#workspace.regional.weekStart),
  );
  /** To whom a card is due soon on every day of the horizon: for what is looked at by its day. */
  readonly #ahead = $derived.by(() => ({
    ...this.reader,
    soon: addDays(this.reader.today, HORIZON_DAYS - 1),
  }));
  /** The board looked at alone, while it is one of those read. */
  readonly boardId = $derived.by(() =>
    this.#store.boards.some(({ id }) => id === this.#boardId) ? this.#boardId : undefined,
  );
  /** What of the horizon is looked at alone; a day that has gone by is on it no more. */
  readonly due = $derived.by(() => horizonKeys(this.reader.today).find((key) => key === this.#due));
  readonly narrowed = $derived(
    this.boardId !== undefined || this.due !== undefined || this.query.trim() !== '',
  );
  readonly #found = $derived.by(() =>
    filterWork(this.#store.items, { boardId: this.boardId, query: this.query }),
  );
  readonly #onDay = $derived(
    this.due === undefined ? this.#found : this.#found.filter(this.#isDue),
  );
  /** The headline, whatever day is looked at: that is one of those it sums up. */
  readonly tally = $derived(tallyWork(this.#found, this.reader, this.withDone));
  /** What each lens shows. */
  readonly lenses = $derived(
    this.due === undefined
      ? this.tally.lenses
      : tallyWork(this.#onDay, this.#ahead, this.withDone).lenses,
  );
  readonly items = $derived(this.#onDay.filter(this.#isShown));
  /** The cards of the lens by their day, those of the days not looked at with them. */
  readonly horizon = $derived(horizonOf(this.#found.filter(this.#isAhead), this.reader));
  readonly entries = $derived.by(() => {
    const { locale } = this.#workspace;
    return workEntries(
      sortWork(this.items, this.sorting, locale),
      this.grouping,
      this.reader,
      locale,
    );
  });

  /** The cards of the list in the order it shows them. */
  readonly shown = $derived(
    this.entries.flatMap((entry) => (entry.kind === 'card' ? [entry.item] : [])),
  );

  constructor(workspace: Workspace, store: MyWorkStore, today: DeviceToday) {
    this.#workspace = workspace;
    this.#store = store;
    this.#today = today;
  }

  get grouping(): WorkGrouping {
    return this.#arranged[this.lens].grouping;
  }

  get sorting(): WorkSorting {
    return this.#arranged[this.lens].sorting;
  }

  /** Arranges the lens shown, the others as they were. */
  arrange(change: Partial<Arrangement>): void {
    const { lens } = this;
    this.#arranged = { ...this.#arranged, [lens]: { ...this.#arranged[lens], ...change } };
  }

  /** Looks at one board alone, or at all of them. */
  only(boardId: string | undefined): void {
    this.#boardId = boardId;
  }

  /** Looks at what is late or due on one day alone; or at all of it again, asked for the same. */
  onlyDue(key: HorizonKey): void {
    this.#due = this.due === key ? undefined : key;
  }

  clear(): void {
    this.query = '';
    this.#boardId = undefined;
    this.#due = undefined;
  }
}
