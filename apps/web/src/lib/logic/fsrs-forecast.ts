/**
 * What a deck of flashcards asks for: the cards due on each of the next thirty days, how
 * far its cards have come, and how much of what was reviewed is likely still remembered.
 *
 * All of it is read off the cards given and holds for them alone: of a part of a deck (the
 * cards due, or those a list was cut to) it says nothing about the rest.
 */
import { addDays, dateOfInstant, daysBetween, type CalendarDate } from './dates.ts';
import { isLeech } from './fsrs-deck-filter.ts';

/** The days counted after today. */
export const FORECAST_DAYS = 30;
/** The stability, in days, from which a card in review is mature. */
export const MATURE_STABILITY_DAYS = 21;

const DAY_MS = 86_400_000;

export interface ForecastCard {
  readonly state: 'new' | 'learning' | 'review' | 'relearning';
  /** Days until the card is recalled nine times in ten; 0 before its first review. */
  readonly stability: number;
  readonly lapses: number;
  readonly dueAt: number;
  readonly lastReviewAt: number | null;
}

export interface ForecastDay {
  /** 0 is today, with everything overdue. */
  readonly dayOffset: number;
  readonly date: CalendarDate;
  readonly count: number;
}

export interface DeckForecast {
  /** Today and the {@link FORECAST_DAYS} days after it. */
  readonly days: readonly ForecastDay[];
  /** The cards overdue or due by the end of today. */
  readonly backlog: number;
  /** The cards due on the days after today, and those due after the last of them. */
  readonly scheduled: number;
  readonly later: number;
  /** The first of the busiest days after today; none where nothing is due on any. */
  readonly peak: ForecastDay | undefined;
  /** `scheduled` over the days after today. */
  readonly dailyAverage: number;
  /** Each card once, by its state; one in review by its stability too. */
  readonly stages: {
    readonly new: number;
    readonly learning: number;
    readonly young: number;
    readonly mature: number;
    readonly relearning: number;
  };
  /** Counted in `stages` as well: a leech is in one of the states. */
  readonly leeches: number;
  /** The mean of {@link retrievability} over the `reviewed` cards, 0 to 1; `null` without one. */
  readonly recall: number | null;
  readonly reviewed: number;
}

/**
 * The chance that a card of `stability` is recalled `elapsedDays` after its last review, on
 * the forgetting curve `R(t, S) = 1 / (1 + t / 9S)`: 1 at the review, 0.9 after `stability`
 * days. An estimate for the reader to look at. The server schedules by a curve of its own
 * (FSRS-5's), which agrees at both of those points and falls more slowly after the second.
 */
export function retrievability(elapsedDays: number, stability: number): number {
  return 1 / (1 + Math.max(0, elapsedDays) / (9 * stability));
}

function stageOf(card: ForecastCard): keyof DeckForecast['stages'] {
  if (card.state !== 'review') return card.state;
  return card.stability >= MATURE_STABILITY_DAYS ? 'mature' : 'young';
}

/** The first of `days` with the most cards, or none where none has any. */
function busiest(days: readonly ForecastDay[]): ForecastDay | undefined {
  let most: ForecastDay | undefined;
  for (const day of days) {
    if (day.count > (most?.count ?? 0)) most = day;
  }
  return most;
}

/** The forecast of `cards` at `nowMs`, its days those of a reader in `timeZone`. */
export function forecastDeck(
  cards: readonly ForecastCard[],
  nowMs: number,
  timeZone: string,
): DeckForecast {
  const today = dateOfInstant(nowMs, timeZone);
  const counts = new Array<number>(FORECAST_DAYS + 1).fill(0);
  const stages = { new: 0, learning: 0, young: 0, mature: 0, relearning: 0 };
  let [later, recalled, reviewed] = [0, 0, 0];
  for (const card of cards) {
    const offset = Math.max(0, daysBetween(today, dateOfInstant(card.dueAt, timeZone)));
    if (offset > FORECAST_DAYS) later += 1;
    else counts[offset] = (counts[offset] ?? 0) + 1;
    stages[stageOf(card)] += 1;
    if (card.lastReviewAt !== null && card.stability > 0) {
      recalled += retrievability((nowMs - card.lastReviewAt) / DAY_MS, card.stability);
      reviewed += 1;
    }
  }
  const days = counts.map((count, dayOffset) => ({
    dayOffset,
    date: addDays(today, dayOffset),
    count,
  }));
  const backlog = counts[0] ?? 0;
  const scheduled = cards.length - backlog - later;
  return {
    days,
    backlog,
    scheduled,
    later,
    peak: busiest(days.slice(1)),
    dailyAverage: scheduled / FORECAST_DAYS,
    stages,
    leeches: cards.filter(isLeech).length,
    recall: reviewed === 0 ? null : recalled / reviewed,
    reviewed,
  };
}
