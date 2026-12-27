/**
 * How the reader looks at their work: the lens, what narrows it, and for each lens its own
 * grouping and order, with the list and the counts that follow from them.
 */
import { workEntries, sortWork } from '$lib/logic/my-work-list.ts';
import {
  filterWork,
  inLens,
  tallyWork,
  workReader,
  type WorkGrouping,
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
  #arranged = $state.raw<Readonly<Record<WorkLens, Arrangement>>>({
    assigned: BY_DUE,
    due: BY_DUE,
    unassigned: BY_DUE,
    // One group, so that the latest done is first whatever its board.
    completed: { grouping: 'status', sorting: 'updated' },
  });

  readonly reader = $derived.by(() =>
    workReader(this.#workspace.me?.id ?? '', this.#today.date, this.#workspace.regional.weekStart),
  );
  /** The board looked at alone, while it is one of those read. */
  readonly boardId = $derived.by(() =>
    this.#store.boards.some(({ id }) => id === this.#boardId) ? this.#boardId : undefined,
  );
  readonly narrowed = $derived(this.boardId !== undefined || this.query.trim() !== '');
  readonly #found = $derived.by(() =>
    filterWork(this.#store.items, { boardId: this.boardId, query: this.query }),
  );
  readonly tally = $derived(tallyWork(this.#found, this.reader, this.withDone));
  readonly items = $derived(
    this.#found.filter((item) => inLens(item, this.lens, this.reader, this.withDone)),
  );
  readonly entries = $derived.by(() => {
    const { locale } = this.#workspace;
    return workEntries(
      sortWork(this.items, this.sorting, locale),
      this.grouping,
      this.reader,
      locale,
    );
  });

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

  clear(): void {
    this.query = '';
    this.#boardId = undefined;
  }
}
