/**
 * What the reader did on the days before the story's: twelve weeks of their routines, and
 * flashcards gone over well or badly, which come back spread over the next month. Both are
 * written through the app's own calls, with the world's clock set back to the day of each.
 */
import { addDays, dateOfInstant } from '$lib/logic/dates.ts';
import type { FsrsRating } from '$lib/state/fsrs-types.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import { bi, STORY_COURSE_ID, STORY_TEAM_WS_ID, type StoryLocaleCode } from './ids.ts';

const DAY = 86_400_000;
const TODAY = dateOfInstant(STORY_NOW, 'Asia/Seoul');

/** A world whose clock can be set back for as long as something is written in it. */
export class StoryWorld extends World {
  #set: number | undefined;

  constructor() {
    super(() => STORY_NOW);
  }

  override now(): number {
    return this.#set ?? super.now();
  }

  /** Has `write` done as it would have been `daysAgo` days before the story's. */
  async onDayBefore<T>(daysAgo: number, write: () => Promise<T>): Promise<T> {
    this.#set = STORY_NOW - daysAgo * DAY;
    try {
      return await write();
    } finally {
      this.#set = undefined;
    }
  }
}

/** The days the strip of a routine goes back, and those before the story's the seeds write. */
const STRIP_DAYS = 12 * 7;
const RECENT_DAYS = 6;

/** Whether a day so long ago was kept: on which weekdays, 0 for Monday, and one in how many was missed. */
interface Habit {
  readonly routineId: string;
  readonly weekdays: readonly number[];
  readonly missedEvery: number;
  /** What was reached on a day, in the unit of the routine. */
  readonly valueOf: (daysAgo: number) => number;
}

/** Writes the reader's `habits` on the days of twelve weeks before those the seeds write one by one. */
export async function seedRoutineHistory(
  world: StoryWorld,
  backend: MemoryBackend,
  habits: readonly Habit[],
): Promise<void> {
  const routines = await backend.routines();
  for (let daysAgo = STRIP_DAYS; daysAgo >= RECENT_DAYS; daysAgo -= 1) {
    const date = addDays(TODAY, -daysAgo);
    const weekday = (new Date(`${date}T00:00:00Z`).getUTCDay() + 6) % 7;
    for (const { routineId, weekdays, missedEvery, valueOf } of habits) {
      if (!weekdays.includes(weekday) || daysAgo % missedEvery === 0) continue;
      const value = valueOf(daysAgo);
      await world.onDayBefore(daysAgo, () =>
        routines.putLog(STORY_TEAM_WS_ID, routineId, date, { value }),
      );
    }
  }
}

interface Studied {
  readonly en: readonly [front: string, back: string];
  readonly ko: readonly [front: string, back: string];
  /** How each review went, by how many days ago it was. */
  readonly reviews: readonly (readonly [daysAgo: number, rating: FsrsRating])[];
}

const STUDIED: readonly Studied[] = [
  {
    en: ['What does `Send` promise?', 'A value may be moved to another thread.'],
    ko: ['`Send`는 무엇을 보장하나요?', '값을 다른 스레드로 옮겨도 안전합니다.'],
    reviews: [[1, 'good']],
  },
  {
    en: ['What does `Sync` promise?', 'A reference may be shared between threads.'],
    ko: ['`Sync`는 무엇을 보장하나요?', '참조를 여러 스레드가 함께 써도 안전합니다.'],
    reviews: [
      [5, 'good'],
      [3, 'good'],
    ],
  },
  {
    en: ['When is a value dropped?', 'When its owner goes out of scope.'],
    ko: ['값은 언제 드롭되나요?', '소유자가 스코프를 벗어날 때입니다.'],
    reviews: [
      [12, 'good'],
      [9, 'good'],
      [4, 'good'],
    ],
  },
  {
    en: ['What does `Pin` prevent?', 'Moving a value that others point into.'],
    ko: ['`Pin`은 무엇을 막나요?', '다른 곳에서 가리키는 값이 옮겨지는 것을 막습니다.'],
    reviews: [
      [20, 'good'],
      [15, 'hard'],
      [9, 'good'],
      [2, 'good'],
    ],
  },
  {
    en: ['What does `?` do with an error?', 'Converts it with `From` and returns it.'],
    ko: ['`?`는 오류를 어떻게 다루나요?', '`From`으로 바꾸어 바로 돌려줍니다.'],
    reviews: [
      [9, 'easy'],
      [3, 'easy'],
    ],
  },
  {
    en: ['Which lock lets many read?', '`RwLock`, until one writes.'],
    ko: ['여럿이 함께 읽는 잠금은?', '쓰는 쪽이 없는 동안의 `RwLock`입니다.'],
    reviews: [[2, 'easy']],
  },
  {
    en: ['What ends a `select!` branch?', 'Its future is dropped as another completes.'],
    ko: ['`select!`의 분기는 어떻게 끝나나요?', '다른 분기가 끝나면 Future가 드롭됩니다.'],
    reviews: [
      [6, 'good'],
      [4, 'again'],
      [3, 'good'],
    ],
  },
];

/** Cards of the course gone over before, which come back over the next weeks. */
export async function seedStudiedCards(
  world: StoryWorld,
  backend: MemoryBackend,
  locale: StoryLocaleCode,
): Promise<void> {
  const fsrs = await backend.fsrs();
  for (const { en, ko, reviews } of STUDIED) {
    const made = await world.onDayBefore((reviews[0]?.[0] ?? 0) + 1, () =>
      fsrs.createCard(STORY_TEAM_WS_ID, {
        deckContainerId: STORY_COURSE_ID,
        cardKind: 'qa',
        front: bi(locale, en[0], ko[0]),
        back: bi(locale, en[1], ko[1]),
        tags: ['rust'],
      }),
    );
    for (const [daysAgo, rating] of reviews) {
      await world.onDayBefore(daysAgo, () => fsrs.reviewCard(STORY_TEAM_WS_ID, made.id, rating));
    }
  }
}
