/** What a deck asks for over thirty days: its days in the reader's zone, its stages, its recall. */
import { describe, expect, it } from 'vitest';

import {
  forecastDeck,
  retrievability,
  type DeckForecast,
  type ForecastCard,
} from '$lib/logic/fsrs-forecast.ts';

const DAY = 86_400_000;
/** 23:30 on 2 December in Seoul, and still the afternoon of that day in UTC. */
const NOW = Date.UTC(2026, 11, 2, 14, 30);

const card = (over: Partial<ForecastCard> = {}): ForecastCard => ({
  state: 'review',
  stability: 10,
  lapses: 0,
  dueAt: NOW,
  lastReviewAt: null,
  ...over,
});
const due = (...days: number[]) => days.map((day) => card({ dueAt: NOW + day * DAY }));
const busy = ({ days }: DeckForecast) =>
  days.filter((day) => day.count > 0).map((day) => [day.dayOffset, day.date, day.count]);

describe('the days of a forecast', () => {
  it('counts what is overdue with today, thirty days after it one by one, and the rest as later', () => {
    const forecast = forecastDeck(due(-400, -1, 0, 1, 30, 30, 31, 9000), NOW, 'UTC');
    expect(forecast.days).toHaveLength(31);
    expect(busy(forecast)).toEqual([
      [0, '2026-12-02', 3],
      [1, '2026-12-03', 1],
      [30, '2027-01-01', 2],
    ]);
    expect(forecast).toMatchObject({ backlog: 3, scheduled: 3, later: 2 });
  });

  it('puts a card on the day it is due where the reader is', () => {
    const soon = [card({ dueAt: NOW + 3_600_000 })];
    expect(busy(forecastDeck(soon, NOW, 'UTC'))).toEqual([[0, '2026-12-02', 1]]);
    expect(busy(forecastDeck(soon, NOW, 'Asia/Seoul'))).toEqual([[1, '2026-12-03', 1]]);
  });

  it('counts whole days over the day the clocks change', () => {
    // Midnight to midnight in New York, 25 hours on 1 November 2026.
    const eve = Date.UTC(2026, 10, 1, 4, 30);
    const next = [24.25, 24.75].map((hours) => card({ dueAt: eve + hours * 3_600_000 }));
    expect(busy(forecastDeck(next, eve, 'America/New_York'))).toEqual([
      [0, '2026-11-01', 1],
      [1, '2026-11-02', 1],
    ]);
  });

  it('takes the first of the busiest days after today, and the average of those days alone', () => {
    const forecast = forecastDeck(due(0, 0, 0, 0, 5, 5, 9, 9, 12), NOW, 'UTC');
    expect(forecast.peak).toEqual({ dayOffset: 5, date: '2026-12-07', count: 2 });
    expect(forecast.dailyAverage).toBeCloseTo(5 / 30);
    expect(forecastDeck(due(0, 40), NOW, 'UTC').peak).toBeUndefined();
  });
});

describe('the stages and the recall of a deck', () => {
  it('has each card in one stage, parts the reviewed ones at 21 days, and counts leeches beside', () => {
    const { stages, leeches } = forecastDeck(
      [
        card({ state: 'new', stability: 0 }),
        card({ state: 'learning', stability: 40 }),
        card({ stability: 20.9 }),
        card({ stability: 21, lapses: 1 }),
        card({ stability: 300, lapses: 2 }),
        card({ state: 'relearning', stability: 1, lapses: 5 }),
      ],
      NOW,
      'UTC',
    );
    expect(stages).toEqual({ new: 1, learning: 1, young: 1, mature: 2, relearning: 1 });
    expect(leeches).toBe(2);
  });

  it('forgets a tenth in as many days as a card is stable, and nothing before its review', () => {
    expect(retrievability(0, 5)).toBe(1);
    expect(retrievability(5, 5)).toBeCloseTo(0.9);
    // As the server's curve has it, `(1 + 19/81 * 9) ^ -0.5`.
    expect(retrievability(45, 5)).toBeCloseTo(0.567, 3);
    expect(retrievability(-3, 5)).toBe(1);
  });

  it('averages the cards that were reviewed, and has no estimate without one', () => {
    const cards = [
      card({ lastReviewAt: NOW }),
      card({ lastReviewAt: NOW - 90 * DAY }),
      card({ lastReviewAt: NOW - 90 * DAY, stability: 0 }),
      card({ state: 'new', stability: 0 }),
    ];
    const forecast = forecastDeck(cards, NOW, 'UTC');
    expect(forecast.recall).toBeCloseTo(0.783, 3);
    expect(forecast.reviewed).toBe(2);
    expect(forecastDeck([card()], NOW, 'UTC')).toMatchObject({ recall: null, reviewed: 0 });
    expect(forecastDeck([], NOW, 'UTC')).toMatchObject({ backlog: 0, dailyAverage: 0 });
  });
});
