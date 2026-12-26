/** A day of the hub of today to test its tools on, over the backend in memory. */
import { vi } from 'vitest';

import type { Card, DoneRule } from '$lib/logic/wire.ts';
import type { CardSummary } from '$lib/state/backend.ts';
import { timeTracker, type TimeTracker } from '$lib/state/time.svelte.ts';
import { TodayHubStore } from '$lib/state/today-hub.svelte.ts';

import { openFirstBoard, OWNER, STATUS, type Setup } from '../../state/support.ts';

/** Noon on Sunday, 27 December 2026 in Seoul, and still the 26th in Los Angeles. */
export const NOON_IN_SEOUL = Date.UTC(2026, 11, 27, 3, 0);
export const MINUTE = 60_000;

const DONE: DoneRule = { kind: 'option', propertyId: STATUS, optionIds: ['done'] };

export interface TodayMade extends Setup {
  store: TodayHubStore;
  boardId: string;
  workspaceId: string;
  /** Makes a card of the reader's due on `due`. */
  addCard: (
    title: string,
    due: string,
    more?: Card['fields']['properties'],
  ) => Promise<CardSummary>;
}

/**
 * The page is at `now`. Its timers go on by themselves, as what waits for the screen needs
 * (`waitFor`), unless the test is to pass the time of them too (`ticks`).
 */
export function stopClock({ now = NOON_IN_SEOUL, ticks = false } = {}): void {
  vi.useFakeTimers({
    now,
    toFake: ticks ? ['Date', 'setInterval', 'clearInterval'] : ['Date'],
  });
}

/** The first board with a due date, what done is, and the reader's cards, in `zone`. */
export async function makeToday(zone = 'Asia/Seoul'): Promise<TodayMade> {
  const made = await openFirstBoard();
  const { workspace, backend, board } = made;
  await workspace.changeSettings({ timeZone: zone });
  await board.changeBoard((current) => ({
    ...current,
    doneWhen: DONE,
    dueDatePropertyId: 'due',
    cardProperties: [
      ...current.cardProperties,
      { id: 'due', name: 'Due', type: 'date', options: [] },
      { id: 'finished', name: 'Completed', type: 'date', options: [] },
    ],
  }));
  const { boardId } = board;
  const addCard: TodayMade['addCard'] = (title, due, more = {}) =>
    backend.createCard(boardId, {
      title,
      properties: {
        [STATUS]: 'todo',
        [OWNER]: workspace.me?.id ?? '',
        due: { from: due },
        ...more,
      },
    });
  const store = new TodayHubStore(workspace);
  return { ...made, store, boardId, workspaceId: workspace.info?.id ?? '', addCard };
}

/** The tracker as `TimeHost` keeps it: started once for the page. */
export function startTracker({ workspace }: Pick<TodayMade, 'workspace'>): {
  tracker: TimeTracker;
  stop: () => void;
} {
  const tracker = timeTracker(workspace);
  if (!tracker) throw new Error('the backend in memory logs time');
  return { tracker, stop: tracker.start() };
}
