/**
 * What the focus timer asks of the time log: an entry to run as a focus goes,
 * the end of one it ran, and an entry for a focus that is over.
 *
 * The log is the reader's to change meanwhile, in another tab or on another
 * device, and its clock is the server's. So nothing here assumes that an entry
 * is still as the focus left it: it is read before it is ended, no more than
 * its end is changed, and one that another tab or a lost answer may have made
 * already is looked for before it is made.
 */
import { blockOf, entryRequestOf, pastEntryOf } from '$lib/logic/pomodoro-log.ts';
import type { ClosingEntry, FocusEntry, FocusRecord } from '$lib/logic/pomodoro-timer.ts';
import type { FocusTarget } from '$lib/logic/today-plan-items.ts';
import { isBackendError } from '$lib/state/problems.ts';
import type { TimeTracker } from '$lib/state/time.svelte.ts';
import type { ListTimeEntriesQuery, TimeEntry, TimeTracking } from '$lib/state/time-types.ts';

const PER_PAGE = 200;
/** Far more entries than there are around one focus. */
const MOST_PAGES = 5;

const isGone = (error: unknown): boolean => isBackendError(error) && error.status === 404;

/**
 * How far the clock of the log is ahead of this browser's, given a moment of the log's that was
 * between `asked` and `answered` here: nothing where the two clocks may be the same.
 */
function aheadOf(moment: number, asked: number, answered: number): number {
  if (moment > answered) return moment - answered;
  return Math.min(0, moment - asked);
}

/** An entry a focus is to run, and whether it was started for it. */
export interface RunEntry extends FocusEntry {
  readonly isNew: boolean;
}

/**
 * The entry that runs for `target` already, else a new one; undefined where none could be
 * started. Throws what refused to say whether one still runs.
 */
export async function runEntry(
  tracker: TimeTracker,
  target: FocusTarget | null,
  title: string,
): Promise<RunEntry | undefined> {
  const block = blockOf(target);
  if (block && tracker.active && tracker.isRunningFor(block)) {
    const asked = Date.now();
    try {
      // A change of nothing: the answer says that it still runs, and what time it is there.
      const { id, endedAt, updatedAt } = await tracker.patchEntry(tracker.active.id, {});
      if (endedAt === null) {
        return { id, aheadMs: aheadOf(updatedAt, asked, Date.now()), isNew: false };
      }
    } catch (error) {
      if (!isGone(error)) throw error;
    }
  }
  const asked = Date.now();
  // Refused, it has said why; the focus goes on, and is offered to the log once over.
  const started = await tracker.startTimer(entryRequestOf(target, title));
  if (!started) return undefined;
  const { id, startedAt } = started.entry;
  return { id, aheadMs: aheadOf(startedAt, asked, Date.now()), isNew: true };
}

/** The first entry of the reader's that `query` lists and `is` says is the one. */
async function findEntry(
  api: Pick<TimeTracking, 'listTimeEntries'>,
  query: ListTimeEntriesQuery,
  is: (entry: TimeEntry) => boolean,
): Promise<TimeEntry | undefined> {
  for (let page = 0; page < MOST_PAGES; page += 1) {
    const { entries } = await api.listTimeEntries({ ...query, page, perPage: PER_PAGE });
    const found = entries.find(is);
    if (found || entries.length < PER_PAGE) return found;
  }
  return undefined;
}

/**
 * Whether `entry` was ended by another timer set going, which is where the log ends one: that
 * moment is its end, its last change and the start of the other, and nobody chose it.
 */
async function isCutShort(
  api: Pick<TimeTracking, 'listTimeEntries'>,
  { endedAt, updatedAt }: TimeEntry,
): Promise<boolean> {
  if (endedAt === null || updatedAt !== endedAt) return false;
  const around = { from: endedAt, to: endedAt };
  return (await findEntry(api, around, (one) => one.startedAt === endedAt)) !== undefined;
}

/**
 * Ends the entry of `closing` where its focus ended, if it still runs or ran on until another
 * timer was set going, and answers what the log has of it then; undefined where it has none.
 * One the reader stopped, or set to start after the focus was over, is theirs: it stays as it
 * is, and so does a timer that runs in its place. Of one they changed otherwise only the end
 * is set. Its space is open: a locked one shows none of its entries.
 */
export async function endEntry(
  tracker: TimeTracker,
  api: TimeTracking,
  { entryId, from, to, target }: ClosingEntry,
): Promise<TimeEntry | undefined> {
  const active = await api.getActiveTimeEntry();
  if (active?.id === entryId && active.startedAt <= to) {
    try {
      return await tracker.patchEntry(entryId, { endedAt: to });
    } catch (error) {
      if (!isGone(error)) throw error;
    }
  }
  const blockId = blockOf(target);
  const around = { from, to, ...(blockId ? { blockId } : {}) };
  const entry = await findEntry(api, around, ({ id }) => id === entryId);
  if (!entry?.endedAt || entry.endedAt <= to || entry.startedAt > to) return entry;
  return (await isCutShort(api, entry)) ? tracker.patchEntry(entryId, { endedAt: to }) : entry;
}

/** Puts `record` in the log, unless it has that very stretch on that very thing already. */
export async function logRecord(
  tracker: TimeTracker,
  api: TimeTracking,
  record: FocusRecord,
  title: string,
): Promise<void> {
  const entry = pastEntryOf(record, title);
  const { startedAt, endedAt, blockId } = entry;
  const there = await findEntry(
    api,
    { from: startedAt, to: startedAt, ...(blockId ? { blockId } : {}) },
    (one) =>
      one.startedAt === startedAt && one.endedAt === endedAt && one.blockId === (blockId ?? null),
  );
  if (!there) await tracker.createEntry(entry);
}
