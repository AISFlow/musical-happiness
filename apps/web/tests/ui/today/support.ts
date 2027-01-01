/** A day of the hub of today to test its tools on, over the backend in memory. */
import { onTestFinished, vi } from 'vitest';

import { FocusSession } from '$lib/features/today/focus-session.svelte.ts';
import type { FocusTarget } from '$lib/logic/today-plan-items.ts';
import type { Card, DoneRule } from '$lib/logic/wire.ts';
import type { CardSummary } from '$lib/state/backend.ts';
import { timeTracker, type TimeTracker } from '$lib/state/time.svelte.ts';
import { TodayHubStore } from '$lib/state/today-hub.svelte.ts';

import { openFirstBoard, OWNER, settle, STATUS, type Setup } from '../../state/support.ts';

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

/**
 * The locks a browser has for its tabs, which jsdom has not: one at a time by name, in the order
 * asked for, none for who gives up before, and none (null) at once for who asks for one only if
 * it is there to be had (`ifAvailable`) while it is not. `hold` is another tab, from when it has one of
 * them; what it gives lets go of it, and waits until everyone who has asked for one has had it.
 */
export function browserLocks() {
  const last = new Map<string, Promise<unknown>>();
  const request = vi.fn(
    (
      name: string,
      { signal, ifAvailable = false }: LockOptions,
      work: (lock: Lock | null) => unknown,
    ): Promise<unknown> => {
      const before = last.get(name);
      if (ifAvailable && before) return Promise.resolve().then(() => work(null));
      const givenUp = new Promise<void>((resolve) => {
        signal?.addEventListener('abort', () => {
          resolve();
        });
      });
      const turn = Promise.race([Promise.allSettled([before]), givenUp]).then(() => {
        signal?.throwIfAborted();
        return work({ name, mode: 'exclusive' });
      });
      const over = Promise.allSettled([before, turn]);
      last.set(name, over);
      void over.then(() => {
        if (last.get(name) === over) last.delete(name);
      });
      return turn;
    },
  );
  Object.defineProperty(navigator, 'locks', { configurable: true, value: { request } });
  const held: (() => void)[] = [];
  const allHad = (): Promise<unknown> => Promise.allSettled(last.values());
  onTestFinished(async () => {
    for (const letGo of held) letGo();
    await allHad();
    Reflect.deleteProperty(navigator, 'locks');
  });
  const hold = async (name: string): Promise<() => Promise<unknown>> => {
    let letGo: () => void = () => undefined;
    const turn = new Promise<void>((resolve) => {
      letGo = resolve;
    });
    held.push(letGo);
    await new Promise<void>((resolve) => {
      void request(name, {}, () => {
        resolve();
        return turn;
      });
    });
    return () => {
      letGo();
      return allHad();
    };
  };
  return { request, hold };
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

/**
 * A card of today, the page's tracker and the focus timer, attached as the app has it. `stops`
 * takes what lets the timer go, and then the tracker.
 */
export async function makeFocus(stops: (() => void)[]) {
  const made = await makeToday();
  const card = await made.addCard('Write the paper', '2026-12-27');
  const { tracker, stop } = startTracker(made);
  const session = new FocusSession(made.workspace, made.workspace.me?.id ?? '');
  stops.push(session.attach(), stop);
  await settle();
  const target: FocusTarget = {
    kind: 'card',
    workspaceId: made.workspaceId,
    containerId: made.boardId,
    refId: card.id,
  };
  const entries = async () => (await made.backend.time.listTimeEntries({})).entries;
  /** How long each entry of the time log is, in minutes. */
  const logged = async () =>
    (await entries()).map((entry) => ((entry.endedAt ?? Infinity) - entry.startedAt) / MINUTE);
  return { ...made, card, tracker, session, target, entries, logged };
}

/** Lets `minutes` pass, the clock of the page ticking. */
export async function pass(minutes: number): Promise<void> {
  await vi.advanceTimersByTimeAsync(minutes * MINUTE);
  await settle();
}
