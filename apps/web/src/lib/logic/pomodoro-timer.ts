/**
 * The focus timer of the hub of today as one value: focus, a short break after
 * each, a long one after every fourth. The value holds when it was set going
 * and never a count that ticks, so a page loaded again, a tab that slept and
 * two tabs side by side all reckon the same time from it (`settled`).
 *
 * The next stretch waits for the reader: a break nobody saw begin is no break.
 *
 * Time the tracker records and time it does not are kept apart. A focus with a
 * time entry running (`entry`) owes that entry its end (`closing`) once it is
 * paused, left or over; one without leaves a record the reader may still put
 * in the time log (`records`), and so does what an entry turns out not to have
 * (`withClosed`). So no minute is counted twice, and none is lost with the
 * page.
 */
import type { FocusTarget } from './today-plan-items.ts';

export type FocusPhase = 'focus' | 'short' | 'long';

export interface FocusLengths {
  readonly focusMin: number;
  readonly shortMin: number;
  readonly longMin: number;
}

/** The time entry a focus runs. */
export interface FocusEntry {
  readonly id: string;
  /** How far the clock of the time log is ahead of this browser's, as its answers told. */
  readonly aheadMs: number;
}

/** A time entry that is to end, and the focus it was run for, by the clock of the time log. */
export interface ClosingEntry {
  readonly entryId: string;
  readonly from: number;
  readonly to: number;
  readonly target: FocusTarget | null;
}

/** Focus the time log does not have. */
export interface FocusRecord {
  /** The same in every tab, each of which may be the one to see the focus end. */
  readonly id: string;
  readonly endedAt: number;
  readonly ms: number;
  readonly target: FocusTarget | null;
  /** The tab that is putting it in the time log, and since when; null while none is. */
  readonly saving: { readonly by: string; readonly at: number } | null;
}

export interface FocusState {
  readonly lengths: FocusLengths;
  readonly phase: FocusPhase;
  readonly status: 'idle' | 'running' | 'paused';
  /** Of this stretch, before it was last set going. */
  readonly spentMs: number;
  /** Of `spentMs`, what a time entry has. */
  readonly loggedMs: number;
  /** When it was last set going; null unless it runs. */
  readonly runningSince: number | null;
  /** When this stretch was last paused, which it stays when it is set going again. */
  readonly pausedAt: number | null;
  /** Focuses finished since the last long break. */
  readonly focusesDone: number;
  readonly target: FocusTarget | null;
  /** Whether a focus runs a time entry as it goes. */
  readonly tracks: boolean;
  readonly entry: FocusEntry | null;
  readonly closing: readonly ClosingEntry[];
  readonly records: readonly FocusRecord[];
  /** The stretch that ended by itself last, until another is set going. */
  readonly ended: { readonly phase: FocusPhase; readonly at: number } | null;
}

export const FOCUS_PRESETS = [
  { focusMin: 25, shortMin: 5, longMin: 15 },
  { focusMin: 50, shortMin: 10, longMin: 20 },
] as const satisfies readonly FocusLengths[];

/** The fewest and the most minutes of a stretch the reader sets. */
export const LENGTH_LIMITS = { min: 1, max: 180 } as const;
export const FOCUSES_BEFORE_LONG = 4;
/** The most stretches kept for the time log; the oldest goes first. */
export const MAX_RECORDS = 12;
/** A focus left before this is not offered to the time log. */
const WORTH_KEEPING_MS = 60_000;
const MINUTE_MS = 60_000;

export const FIRST_FOCUS: FocusState = {
  lengths: FOCUS_PRESETS[0],
  phase: 'focus',
  status: 'idle',
  spentMs: 0,
  loggedMs: 0,
  runningSince: null,
  pausedAt: null,
  focusesDone: 0,
  target: null,
  tracks: false,
  entry: null,
  closing: [],
  records: [],
  ended: null,
};

export function lengthOf(state: Pick<FocusState, 'lengths' | 'phase'>): number {
  const { focusMin, shortMin, longMin } = state.lengths;
  return { focus: focusMin, short: shortMin, long: longMin }[state.phase] * MINUTE_MS;
}

/** The time of this stretch gone by at `now`, a clock set back counting none. */
export function spentOf(state: FocusState, now: number): number {
  const running = state.runningSince === null ? 0 : Math.max(0, now - state.runningSince);
  return Math.min(lengthOf(state), state.spentMs + running);
}

export const remainingOf = (state: FocusState, now: number): number =>
  lengthOf(state) - spentOf(state, now);

/** `state` with the focus on `target` between two moments as a record, if it is worth keeping. */
function withRecordOf(
  state: FocusState,
  from: number,
  to: number,
  target: FocusTarget | null,
): FocusState {
  const id = `${from}-${to}-${target?.refId ?? ''}`;
  if (to - from < WORTH_KEEPING_MS || state.records.some((one) => one.id === id)) return state;
  const record = { id, endedAt: to, ms: to - from, target, saving: null };
  return { ...state, records: [...state.records, record].slice(-MAX_RECORDS) };
}

/**
 * `state` with what no entry has of a focus of `spentMs` as a record, if it is worth keeping:
 * the whole of it untracked, and of a tracked one what ran while no entry could be started.
 */
function withRecord(state: FocusState, spentMs: number, endedAt: number): FocusState {
  if (state.phase !== 'focus') return state;
  return withRecordOf(state, endedAt - (spentMs - state.loggedMs), endedAt, state.target);
}

/**
 * `state` with the entry it runs told its end: `ms` of focus since it was last set going. What
 * was focused before that with no entry is a record of its own, up to the pause between them.
 */
function withEntryClosed(state: FocusState, ms: number): FocusState {
  if (!state.entry) return state;
  const from = (state.runningSince ?? 0) + state.entry.aheadMs;
  const closing = { entryId: state.entry.id, from, to: from + ms, target: state.target };
  return {
    ...withRecord(state, state.spentMs, state.pausedAt ?? state.runningSince ?? 0),
    entry: null,
    loggedMs: state.spentMs + ms,
    closing: [...state.closing, closing],
  };
}

/** A stretch that has not begun. */
const AT_START = {
  status: 'idle',
  spentMs: 0,
  loggedMs: 0,
  runningSince: null,
  pausedAt: null,
} as const;

const sinceSetGoing = (state: FocusState, now: number): number =>
  spentOf(state, now) - state.spentMs;

/** The stretch after this one, waiting to be set going. */
function next(state: FocusState, finished: boolean): FocusState {
  const focusesDone =
    state.phase === 'focus' && finished
      ? state.focusesDone + 1
      : state.phase === 'long'
        ? 0
        : state.focusesDone;
  const phase =
    state.phase !== 'focus' ? 'focus' : focusesDone >= FOCUSES_BEFORE_LONG ? 'long' : 'short';
  return { ...state, ...AT_START, focusesDone, phase };
}

/**
 * `state` as it is at `now`: a stretch whose time is up has ended when its time was up,
 * however much later anybody looks. The same value while there is nothing to end.
 */
export function settled(state: FocusState, now: number): FocusState {
  if (state.runningSince === null || remainingOf(state, now) > 0) return state;
  const rest = lengthOf(state) - state.spentMs;
  const at = state.runningSince + rest;
  const closed = withRecord(withEntryClosed(state, rest), lengthOf(state), at);
  return { ...next(closed, true), ended: { phase: state.phase, at } };
}

export function start(state: FocusState, now: number): FocusState {
  if (state.status === 'running') return state;
  return { ...state, status: 'running', runningSince: now, ended: null };
}

export function pause(state: FocusState, now: number): FocusState {
  if (state.runningSince === null) return state;
  const closed = withEntryClosed(state, sinceSetGoing(state, now));
  return {
    ...closed,
    status: 'paused',
    spentMs: spentOf(state, now),
    runningSince: null,
    pausedAt: now,
  };
}

/**
 * What a focus leaves behind when it is left before its time is up. One that is paused was
 * over when it was paused, however much later it is left.
 */
function leave(state: FocusState, now: number): FocusState {
  const endedAt = state.runningSince === null ? (state.pausedAt ?? now) : now;
  const closed = withEntryClosed(state, sinceSetGoing(state, now));
  return withRecord(closed, spentOf(state, now), endedAt);
}

/** Back to the start of the same stretch. */
export function reset(state: FocusState, now: number): FocusState {
  if (state.status === 'idle') return state;
  return { ...leave(state, now), ...AT_START, ended: null };
}

/** On to the next stretch. A focus that was skipped is not one of the four. */
export function skip(state: FocusState, now: number): FocusState {
  return { ...next(leave(state, now), false), ended: null };
}

/** Another thing to focus on: a focus under way on what was before is left. */
export function aimAt(state: FocusState, target: FocusTarget | null, now: number): FocusState {
  if (state.target?.kind === target?.kind && state.target?.refId === target?.refId) return state;
  const ready = state.phase === 'focus' ? reset(state, now) : state;
  return { ...ready, target };
}

/** A focus from its start, whatever was under way: what "start focus" does on a thing. */
export function focusOn(state: FocusState, target: FocusTarget, now: number): FocusState {
  const aimed = aimAt(state, target, now);
  if (aimed.phase === 'focus') return start(aimed, now);
  return start({ ...aimed, ...AT_START, phase: 'focus' }, now);
}

const wholeMinutes = (value: number): number =>
  Math.min(LENGTH_LIMITS.max, Math.max(LENGTH_LIMITS.min, Math.round(value)));

/** Other lengths, for a timer that is not under way. */
export function withLengths(state: FocusState, lengths: FocusLengths): FocusState {
  if (state.status !== 'idle') return state;
  return {
    ...state,
    lengths: {
      focusMin: wholeMinutes(lengths.focusMin),
      shortMin: wholeMinutes(lengths.shortMin),
      longMin: wholeMinutes(lengths.longMin),
    },
  };
}

/** Whether a focus runs a time entry from when it is next set going. */
export function withTracks(state: FocusState, tracks: boolean): FocusState {
  return state.status === 'running' ? state : { ...state, tracks };
}

/** The entry a focus that was just set going runs. */
export function withEntry(state: FocusState, entry: FocusEntry): FocusState {
  return state.status === 'running' && state.phase === 'focus' ? { ...state, entry } : state;
}

/** What the time log has of an entry; it is still running where it has no end. */
export interface LoggedSpan {
  readonly startedAt: number;
  readonly endedAt: number | null;
}

/**
 * `state` with nothing owed to the entry of `closing` any more, which the log now has as
 * `logged` (undefined where it has none): the reader may have stopped it, changed it or
 * taken it away, and it may have started late. The focus it does not cover is a record.
 */
export function withClosed(
  state: FocusState,
  closing: ClosingEntry,
  logged: LoggedSpan | undefined,
): FocusState {
  const { entryId, from, to, target } = closing;
  if (!state.closing.some((one) => one.entryId === entryId)) return state;
  const rest = { ...state, closing: state.closing.filter((one) => one.entryId !== entryId) };
  const start = logged ? Math.max(from, logged.startedAt) : to;
  const end = logged ? Math.min(to, logged.endedAt ?? to) : to;
  if (start >= end) return withRecordOf(rest, from, to, target);
  return withRecordOf(withRecordOf(rest, from, start, target), end, to, target);
}

/** How long a tab has to put a record in the time log before another may. */
const SAVING_MS = 30_000;

/** Whether a tab other than `tab` is putting `record` in the time log at `now`. */
export const isSavedElsewhere = (record: FocusRecord, tab: string, now: number): boolean =>
  record.saving !== null &&
  record.saving.by !== tab &&
  Math.abs(now - record.saving.at) < SAVING_MS;

export function withSaving(
  state: FocusState,
  id: string,
  saving: FocusRecord['saving'],
): FocusState {
  return {
    ...state,
    records: state.records.map((one) => (one.id === id ? { ...one, saving } : one)),
  };
}

export function withoutRecord(state: FocusState, id: string): FocusState {
  return { ...state, records: state.records.filter((one) => one.id !== id) };
}

/** The minutes left at which a stretch longer than twice that is worth a word. */
const MILESTONES_MIN = [5, 1] as const;

/**
 * The minutes left the reader is told of as the time left goes from `before` to `after`: the
 * fewest of those passed, so that a page that slept says where the stretch is and no more.
 */
export function milestonePassed(
  state: FocusState,
  before: number,
  after: number,
): number | undefined {
  return MILESTONES_MIN.findLast((minutes) => {
    const at = minutes * MINUTE_MS;
    return lengthOf(state) > 2 * at && before > at && after <= at && after > 0;
  });
}
