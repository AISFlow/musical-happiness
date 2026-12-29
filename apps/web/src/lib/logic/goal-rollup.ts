/**
 * The boards a goal's key results count cards of, added up, and the check-in that is drafted
 * from them. A card is done and late here as it is for the reader's work (`my-work.ts`), and
 * the templates of a board are none of its cards, as the server counts them.
 *
 * A check-in is read by everyone who reads the goal, some of whom may not read a board that is
 * private: a draft counts the boards open to the workspace alone, and names none.
 */
import type { GoalPace, ReaderDay } from './goal-forecast.ts';
import { wholePercent } from './goal-view.ts';
import type { GoalView, KeyResultView } from './goal-wire.ts';
import { workItems, type WorkBoard } from './my-work.ts';
import { CONTAINER_VISIBILITY_OPEN, type Card, type Container } from './wire.ts';

export interface LinkedBoard {
  readonly id: string;
  readonly title: string;
  readonly total: number;
  readonly done: number;
  /** Cards not done whose due day has gone by for the reader. */
  readonly overdue: number;
  /** Whether the board says what done is; without it none of its cards ever is. */
  readonly ruled: boolean;
  /** Open to everyone who works in the workspace, as its goals are; not one for its members alone. */
  readonly open: boolean;
}

export type Rollup = Pick<LinkedBoard, 'total' | 'done' | 'overdue'> & {
  /** Undefined where there are no cards. */
  readonly percent: number | undefined;
};

/** The key results that count the cards of a board among `boards`: one the reader reads here. */
export function boardResults(
  keyResults: readonly KeyResultView[],
  boards: readonly Pick<Container, 'id' | 'kind'>[],
): (KeyResultView & { readonly sourceContainerId: string })[] {
  return keyResults.flatMap((kr) => {
    const { sourceKind, sourceReadable, sourceContainerId } = kr;
    const counts = sourceKind === 'board_cards_done' || sourceKind === 'board_cards_percent';
    if (!counts || !sourceReadable || sourceContainerId === null) return [];
    const found = boards.some(({ id, kind }) => id === sourceContainerId && kind === 'board');
    return found ? [{ ...kr, sourceContainerId }] : [];
  });
}

export function linkedBoard(
  on: WorkBoard,
  cards: readonly Card[],
  { today, timeZone }: ReaderDay,
): LinkedBoard {
  const items = workItems(on, cards, timeZone);
  return {
    id: on.board.id,
    title: on.board.title,
    total: items.length,
    done: items.filter(({ done }) => done).length,
    overdue: items.filter(({ done, dueDay }) => !done && dueDay !== undefined && dueDay < today)
      .length,
    ruled: on.rule !== undefined,
    open: on.board.visibility === CONTAINER_VISIBILITY_OPEN,
  };
}

export function rollupOf(boards: readonly LinkedBoard[]): Rollup {
  const sum = (key: 'total' | 'done' | 'overdue'): number =>
    boards.reduce((all, board) => all + board[key], 0);
  const [total, done] = [sum('total'), sum('done')];
  const percent = total > 0 ? wholePercent((done / total) * 100) : undefined;
  return { total, done, overdue: sum('overdue'), percent };
}

/** The lines of a draft in the reader's language. */
export interface DraftWords {
  /** `gained`: points since the last check-in, where there is a change to tell. */
  readonly progress: (percent: number, gained: number | undefined) => string;
  readonly pace: (pace: GoalPace) => string;
  readonly keyResult: (kr: KeyResultView) => string;
  readonly linked: (rollup: Rollup) => string;
}

/** The most key results a draft names: it is a start to write from, not a report. */
const RESULTS_NAMED = 5;

/**
 * A check-in as a Markdown list: the progress, the pace, the key results (whose values posting
 * it shows to all, whatever they count) and the cards of those of `boards` that are open.
 */
export function draftOf(
  view: GoalView,
  { pace, boards }: { readonly pace: GoalPace; readonly boards: readonly LinkedBoard[] },
  words: DraftWords,
): string {
  const percent = wholePercent(view.progressPercent);
  // Without key results the progress is the last check-in's own: nothing moved it since.
  const last = view.keyResults.length > 0 ? view.latestCheckin : null;
  const rollup = rollupOf(boards.filter(({ open }) => open));
  const gained = last ? percent - wholePercent(last.progressPercent) : 0;
  const lines = [
    words.progress(percent, gained === 0 ? undefined : gained),
    ...(pace.elapsed === undefined ? [] : [words.pace(pace)]),
    ...view.keyResults.slice(0, RESULTS_NAMED).map(words.keyResult),
    ...(rollup.total > 0 ? [words.linked(rollup)] : []),
  ];
  return lines.map((line) => `- ${line}`).join('\n');
}

/**
 * `note` with `draft` after what is written, or in the place of the draft `before` it while
 * that stands as it was put, on lines of its own: one that was written on is the reader's.
 * Undefined where that is more than `max` characters.
 */
export function withDraft(
  note: string,
  draft: string,
  { before, max }: { readonly before: string; readonly max: number },
): string | undefined {
  // Between line breaks it is found on whole lines alone, and found where it begins in `note`.
  const at = before === '' ? -1 : `\n${note}\n`.indexOf(`\n${before}\n`);
  const written = note.trimEnd();
  const next =
    at === -1
      ? `${written}${written && '\n'}${draft}`
      : note.slice(0, at) + draft + note.slice(at + before.length);
  return Array.from(next).length > max ? undefined : next;
}
