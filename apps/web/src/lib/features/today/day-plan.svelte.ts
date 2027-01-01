/**
 * The plan of one day in one workspace, kept in this browser for one reader
 * and the same in every tab. It holds what is planned by identifier alone
 * (`today-time-blocks.ts`).
 *
 * Where the browser keeps nothing (storage off, blocked or full) the plan is
 * this page's alone, and `kept` says so for the screen to tell the reader:
 * another tab's plan does not take its place then, nor does this one take the
 * place of what another tab has kept since. A change made in turn
 * (`changeInTurn`) is not made at all there.
 */
import { on } from 'svelte/events';

import { forgetStored, lookStored, parseStored, writeStored } from '$lib/device-storage.ts';
import { addDays, type CalendarDate } from '$lib/logic/dates.ts';
import {
  blockKey,
  keptPlan,
  placeBlock,
  readPlan,
  removeBlock,
  type TimeBlock,
} from '$lib/logic/today-time-blocks.ts';

const PREFIX = 'fvoci:day-plan:';
/** Days a plan is kept past its own: a reader who flies west is on the day before again. */
const KEPT_DAYS = 2;
/** How often an edit is made anew to what another tab has kept meanwhile. */
const TRIES = 5;
/**
 * How long a turn goes on after its last write. A tab reads its own process's copy of the storage,
 * and Safari hands that copy a write of another tab later than it hands it the lock: by 1 ms as a
 * rule, and by up to 89 ms where the browser had a quarter of a processor.
 */
const HANDED_ON_MS = 200;
/** How long a tab that hangs in its turn is waited for. */
const TURN_WAIT_MS = 5000;

export interface PlanPlace {
  readonly userId: string;
  readonly workspaceId: string;
  readonly date: CalendarDate;
}

/** What came of a change made in turn: the browser would not have it where it is `refused`. */
export type PlanChange = 'kept' | 'same' | 'refused';

type PlanEdit = (blocks: readonly TimeBlock[]) => readonly TimeBlock[];

const planOf = (text: string | null): readonly TimeBlock[] => readPlan(parseStored(text));

/** The edit that plans a thing where `startIn` says among the blocks there are, itself left out. */
export const putIn =
  (
    { kind, refId, durationMin }: Omit<TimeBlock, 'startMin'>,
    startIn: (blocks: readonly TimeBlock[]) => number | undefined,
  ): PlanEdit =>
  (blocks) => {
    const startMin = startIn(removeBlock(blocks, blockKey({ kind, refId })));
    if (startMin === undefined) return blocks;
    return placeBlock(blocks, { kind, refId, startMin, durationMin });
  };

/* eslint-disable svelte/prefer-svelte-reactivity -- no screen reads these */
/** The last change asked for of each plan in this page. */
const turns = new Map<string, Promise<PlanChange>>();
/** Makes the turn this page has at a plan go on for longer. */
const lasting = new Map<string, () => void>();
/** The plans that follow what is kept: the browser tells a page of every write but its own. */
const following = new Set<DayPlan>();
/* eslint-enable svelte/prefer-svelte-reactivity */

/** Ends `HANDED_ON_MS` after the last change kept in this turn. */
async function handOn(key: string): Promise<void> {
  await new Promise<void>((done) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const goOn = (): void => {
      clearTimeout(timer);
      timer = setTimeout(done, HANDED_ON_MS);
    };
    lasting.set(key, goOn);
    goOn();
  });
  lasting.delete(key);
}

/**
 * Runs `work` in the turn this page has at the plan at `key`, or else in its next one. In no turn
 * where the browser has no locks (it has them over HTTPS alone), refuses them, or has given this
 * one to a tab that hangs.
 */
async function amongTabs(key: string, work: () => PlanChange): Promise<PlanChange> {
  const { locks } = navigator as { readonly locks?: Partial<LockManager> };
  if (typeof locks?.request !== 'function') return work();
  const goOn = lasting.get(key);
  if (goOn) {
    const came = work();
    if (came === 'kept') goOn();
    return came;
  }
  return new Promise((resolve) => {
    let isGiven = false;
    const waiting = new AbortController();
    const limit = setTimeout(() => {
      waiting.abort();
    }, TURN_WAIT_MS);
    const begin = (): Promise<PlanChange> => {
      const made = Promise.resolve().then(work);
      resolve(made);
      return made;
    };
    navigator.locks
      .request(key, { signal: waiting.signal }, async () => {
        isGiven = true;
        clearTimeout(limit);
        if ((await begin()) === 'kept') await handOn(key);
      })
      .catch(() => {
        // No lock was given. Where one was, `work` threw, and who asked for it is told.
        clearTimeout(limit);
        if (!isGiven) void begin();
      });
  });
}

/** Runs `work` alone among the changes made in turn to the plan at `key`, in this page and any tab. */
async function inTurn(key: string, work: () => PlanChange): Promise<PlanChange> {
  const turn = Promise.allSettled([turns.get(key)]).then(() => amongTabs(key, work));
  turns.set(key, turn);
  try {
    return await turn;
  } finally {
    if (turns.get(key) === turn) turns.delete(key);
  }
}

export class DayPlan {
  readonly place: PlanPlace;
  /** Whether the day had a plan as it was opened. */
  readonly startedPlanned: boolean;
  readonly #key: string;
  /** What the browser had of the plan when this page last read it or wrote it. */
  #seen: string | null = null;
  blocks = $state.raw<readonly TimeBlock[]>([]);
  /** Whether the browser has the plan as it is here. */
  kept = $state(true);

  constructor(place: PlanPlace) {
    this.place = place;
    this.#key = `${PREFIX}${place.userId}:${place.workspaceId}:${place.date}`;
    this.#read();
    this.startedPlanned = this.blocks.length > 0;
  }

  /** Takes the plan the browser has; where it cannot be read the plan stays as it is. */
  #read(): void {
    const look = lookStored(this.#key);
    if (look.ok) [this.#seen, this.blocks] = [look.text, planOf(look.text)];
  }

  /**
   * Changes the plan: the one the browser has, which another tab may have changed with the word
   * of it (`storage`) still to come, or this page's own where it is not kept. It is written over
   * nothing but what this page has read or written: the browser is looked at once more right
   * before, and where another tab has kept something since, `edit` is made anew to that, so it
   * may be called more than once. False where the edit changed nothing: then nothing is written,
   * and another tab's plan is shown all the same (one too full to add to).
   */
  change(edit: PlanEdit): boolean {
    let look = lookStored(this.#key);
    let next = this.blocks;
    for (let tries = 0; tries < TRIES; tries += 1) {
      // The plan the edit is made to is the one shown, though nothing should come of the edit.
      if (this.kept && look.ok && look.text !== this.#seen) {
        [this.#seen, this.blocks] = [look.text, planOf(look.text)];
      }
      next = edit(this.blocks);
      if (next === this.blocks) return false;
      look = lookStored(this.#key);
      if (!this.kept || !look.ok || look.text === this.#seen) break;
    }
    this.blocks = next;
    const text = next.length > 0 ? JSON.stringify(keptPlan(next)) : null;
    this.kept = look.ok && look.text === this.#seen && writeStored(this.#key, text);
    if (!this.kept) return true;
    this.#seen = text;
    for (const plan of following) if (plan !== this) plan.#hear(this.#key);
    return true;
  }

  /**
   * `change`, one tab after another: each edit is made to what the one before has kept. Where the
   * browser does not keep it, the plan is again the one the edit was made to.
   */
  changeInTurn(edit: PlanEdit): Promise<PlanChange> {
    return inTurn(this.#key, () => {
      const wasKept = this.kept;
      let before = this.blocks;
      const isChanged = this.change((blocks) => {
        before = blocks;
        return edit(blocks);
      });
      if (!isChanged) return 'same';
      if (this.kept) return 'kept';
      [this.blocks, this.kept] = [before, wasKept];
      return 'refused';
    });
  }

  /**
   * Plans a thing where `startIn` says among the blocks that are there as it is put in, those
   * another tab has just added with them. Gives when it starts; undefined where it was not
   * put in, for want of a free time or because the day holds no more.
   */
  add(item: Omit<TimeBlock, 'startMin'>, startIn: Parameters<typeof putIn>[1]): number | undefined {
    return this.change(putIn(item, startIn)) ? this.startOf(item) : undefined;
  }

  /** When a thing starts; undefined for one that is not planned. */
  startOf(item: Pick<TimeBlock, 'kind' | 'refId'>): number | undefined {
    const key = blockKey(item);
    return this.blocks.find((one) => blockKey(one) === key)?.startMin;
  }

  /** Takes what has been kept at `key` (all there was is gone for null), where this is its plan. */
  #hear(key: string | null): void {
    if (this.kept && (key === null || key === this.#key)) this.#read();
  }

  /** Follows what others make of the plan, here and in other tabs, and forgets this reader's old ones. */
  follow(): () => void {
    const oldest = addDays(this.place.date, -KEPT_DAYS);
    const mine = `${PREFIX}${this.place.userId}:`;
    forgetStored((key) => key.startsWith(mine) && key.slice(key.lastIndexOf(':') + 1) < oldest);
    following.add(this);
    const off = on(window, 'storage', ({ key }) => {
      this.#hear(key);
    });
    return () => {
      following.delete(this);
      off();
    };
  }
}
