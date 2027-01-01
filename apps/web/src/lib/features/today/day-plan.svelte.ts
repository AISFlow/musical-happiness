/**
 * The plan of one day in one workspace, kept in this browser for one reader
 * and the same in every tab. It holds what is planned by identifier alone
 * (`today-time-blocks.ts`).
 *
 * The screens change it in turn among the tabs (`changeInTurn`): a change that
 * the browser does not keep (storage off, blocked or full), or that comes once
 * the reader has signed out, is not made at all, and is answered as refused.
 */
import { on } from 'svelte/events';

import {
  forgetStored,
  lookStored,
  parseStored,
  readStored,
  writeStored,
} from '$lib/device-storage.ts';
import { addDays, dateOfInstant, type CalendarDate } from '$lib/logic/dates.ts';
import { wallClockTime } from '$lib/logic/time.ts';
import { minuteOfDay } from '$lib/logic/today-plan-items.ts';
import {
  blockKey,
  freeStart,
  keptPlan,
  placeBlock,
  readPlan,
  removeBlock,
  type TimeBlock,
} from '$lib/logic/today-time-blocks.ts';
import { VIEW_READER, wasSignedInHere } from '$lib/state/view-looks.ts';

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
/**
 * And how long once it has hung, while it has the turn still: as long as a tab that does not hang
 * may hold the one after it, for where the browser does not tell the two apart.
 */
const HUNG_WAIT_MS = 2 * HANDED_ON_MS;
/** Stands for the tab that has a turn where the browser does not say which one that is. */
const SOME_TAB = '';

export interface PlanPlace {
  readonly userId: string;
  readonly workspaceId: string;
  readonly date: CalendarDate;
}

/** What came of a change made in turn: the browser would not have it where it is `refused`. */
export type PlanChange = 'kept' | 'same' | 'refused';

/** When a thing planned for the next free time starts, or why it is not in the plan. */
export type PlannedNext = { readonly at: number } | 'no-room' | 'refused';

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
/** Of each plan, the tab that hangs in its turn at it (`holderOf`). */
const hung = new Map<string, string>();
/** Whom a plan of this page has seen the browser signed in as. */
const readers = new Set<string>();
/** The plans that follow what is kept: the browser tells a page of every write but its own. */
const following = new Set<DayPlan>();
/* eslint-enable svelte/prefer-svelte-reactivity */

/**
 * Whether the browser is signed in as `userId`: not once they have signed out, in this tab or
 * another, nor while someone else is signed in. What they had kept is gone by then
 * (`forgetTodayKept`), and nothing is to bring any of it back: not in a page either that opens its
 * first plan after that. Where the browser could not note who is signed in, there is nobody to
 * tell it by.
 */
function isSignedIn(userId: string): boolean {
  const reader = readStored(VIEW_READER);
  if (reader === userId) readers.add(userId);
  if (reader !== null) return reader === userId;
  return !readers.has(userId) && !wasSignedInHere(userId);
}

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

/** The tab whose turn it is at the plan at `key`: none for undefined. */
async function holderOf(key: string): Promise<string | undefined> {
  const { locks } = navigator as { readonly locks: Partial<LockManager> };
  if (typeof locks.query !== 'function') return SOME_TAB;
  try {
    const { held } = await locks.query();
    const lock = held?.find(({ name }) => name === key);
    return lock && (lock.clientId ?? SOME_TAB);
  } catch {
    return SOME_TAB;
  }
}

/** Notes that `holder` hangs in its turn at the plan at `key`, until that turn has ended. */
function noteHung(key: string, holder: string): void {
  hung.set(key, holder);
  const forget = (): void => void hung.delete(key);
  // A turn of no work, next in line, tells when: the browser names the tab and not its turn, and a
  // tab that has gone on is to be waited for in full again.
  navigator.locks.request(key, {}, forget).catch(forget);
}

/**
 * Runs `work` in the turn this page has at the plan at `key`, or else in its next one. In no turn
 * where the browser has no locks (it has them over HTTPS alone), refuses them, or has given this
 * one to a tab that hangs: that one is waited for once, and but shortly by each change after it.
 * Any other tab is waited for as at first, from when its turn began and however often it changes
 * the plan in it: what it has just written may not be seen here yet.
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
    let isBegun = false;
    const begin = (): Promise<PlanChange> => {
      isBegun = true;
      const made = Promise.resolve().then(work);
      resolve(made);
      return made;
    };
    const waiting = new AbortController();
    let limit: ReturnType<typeof setTimeout> | undefined;
    const waitFor = (holder: Promise<string | undefined>): void => {
      limit = setTimeout(() => void giveUp(holder), TURN_WAIT_MS);
    };
    const giveUp = async (holder: Promise<string | undefined>): Promise<void> => {
      const now = holderOf(key);
      const [had, has] = await Promise.all([holder, now]);
      if (isBegun) return;
      if (had !== undefined && has !== undefined && had !== has) {
        waitFor(now);
        return;
      }
      waiting.abort();
      if (has !== undefined) noteHung(key, has);
    };
    waitFor(holderOf(key));
    const look = async (): Promise<void> => {
      const has = await holderOf(key);
      if (has !== undefined && has === hung.get(key)) waiting.abort();
    };
    // Looked for then and not now: by then the turn may have gone on to another tab.
    const early = hung.has(key) ? setTimeout(() => void look(), HUNG_WAIT_MS) : undefined;
    const stopWaiting = (): void => {
      clearTimeout(limit);
      clearTimeout(early);
    };
    navigator.locks
      .request(key, { signal: waiting.signal }, async () => {
        stopWaiting();
        if ((await begin()) === 'kept') await handOn(key);
      })
      .catch(() => {
        // No lock was given. Where `work` was begun it threw, and who asked for it is told.
        stopWaiting();
        if (!isBegun) void begin();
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
    isSignedIn(place.userId); // noted for after they have signed out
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
   * browser does not keep it, or the reader has signed out, the plan is the one it was.
   */
  changeInTurn(edit: PlanEdit): Promise<PlanChange> {
    return inTurn(this.#key, () => {
      const { userId } = this.place;
      if (!isSignedIn(userId)) return 'refused';
      const wasKept = this.kept;
      let before = this.blocks;
      const isChanged = this.change((blocks) => {
        before = blocks;
        return edit(blocks);
      });
      if (!isChanged) return 'same';
      if (this.kept && isSignedIn(userId)) return 'kept';
      // Signed out of in another tab as it was written, maybe after that one had cleared what was
      // kept: taken away, though a session that ended by itself (401), which leaves a plan be, looks
      // the same from here.
      if (this.kept) writeStored(this.#key, null);
      [this.blocks, this.kept] = [before, wasKept];
      return 'refused';
    });
  }

  /**
   * The next time `durationMin` minutes are free among `blocks`, from this moment on: read as the
   * turn comes, as the minute may be another by then. None where that is on another day.
   */
  nextFree(
    blocks: readonly TimeBlock[],
    durationMin: number,
    timeZone: string,
  ): number | undefined {
    const now = Date.now();
    if (dateOfInstant(now, timeZone) !== this.place.date) return undefined;
    return freeStart(blocks, durationMin, minuteOfDay(now, timeZone));
  }

  /** Plans a thing for the next free time, in turn. One that is planned by then stays where it is. */
  async planNext(item: Omit<TimeBlock, 'startMin'>, timeZone: string): Promise<PlannedNext> {
    const isIt = (block: TimeBlock): boolean => blockKey(block) === blockKey(item);
    const put = putIn(item, (others) => this.nextFree(others, item.durationMin, timeZone));
    let startMin: number | undefined;
    const came = await this.changeInTurn((blocks) => {
      const next = blocks.some(isIt) ? blocks : put(blocks);
      startMin = next.find(isIt)?.startMin;
      return next;
    });
    if (came === 'refused') return came;
    if (startMin === undefined) return 'no-room';
    const [hour, minute] = [Math.floor(startMin / 60), startMin % 60];
    return { at: wallClockTime(this.place.date, hour, minute, timeZone) };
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
