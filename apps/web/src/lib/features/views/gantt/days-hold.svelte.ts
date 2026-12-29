/**
 * Keeps the days in sight where they are when the axis of a Gantt chart
 * changes under them: the zoom, or its first day (a card dated earlier than
 * any before, another "display by", a filter).
 *
 * Where a box is scrolled to is the page's and not ours, so this is an
 * effect: before the page is drawn again the place of a day is read off the
 * old axis, and once it is drawn the box is scrolled to bring that day to
 * the same place on the new one. Today is the day held when its line is in
 * sight (it stays where it is); otherwise the day in the middle of what is
 * in sight.
 *
 * The day is held again at the next change until the reader scrolls: at a
 * far zoom the whole chart may be in sight and the box not scrolled at all,
 * and zooming back in must come back to where the reader was, not to
 * whatever then lay in the middle.
 *
 * "Today" glides to its day. A zoom on the way there would find some day in
 * between: the day it is going to is held until the box has come to it, or the
 * reader scrolls elsewhere.
 */
import { tick, untrack } from 'svelte';
import { on } from 'svelte/events';

import { calendarDate, daysBetween, type CalendarDate } from '$lib/logic/dates.ts';
import type { Axis } from '$lib/logic/gantt.ts';

export interface HoldSource {
  axis: () => Axis;
  /** Today on the reader's calendar. */
  today: () => CalendarDate;
  /** The box that scrolls; undefined while it is not drawn. */
  scroller: () => HTMLElement | undefined;
  /** How wide the days in sight are, in pixels: the box less the column of titles. */
  room: () => number;
  /** The size of 1rem in pixels. */
  rem: () => number;
}

/** Days are counted from here, with their fraction: any day does. */
const FROM = calendarDate(2000, 1, 1);

export class DaysHold {
  readonly #source: HoldSource;
  /** The axis the page shows; the one before it, while a new one is being drawn. */
  #drawn: Axis | undefined;
  /** The day held last, how far into the days in sight, and where the box was scrolled to for it. */
  #held: { day: number; at: number; left: number } | undefined;
  /** The day the box is gliding to, where it will stop, and how far it still had to go. */
  #aim: { day: number; at: number; left: number; far: number } | undefined;

  /** To be made while a component is: it follows the axis from then on. */
  constructor(source: HoldSource) {
    this.#source = source;
    $effect.pre(() => {
      const next = source.axis();
      const before = this.#drawn;
      this.#drawn = next;
      const scroller = source.scroller();
      if (!scroller || !before) return;
      if (before.first === next.first && before.dayWidth === next.dayWidth) return;
      const left = scroller.scrollLeft;
      const held = this.#held;
      const still = held && Math.abs(held.left - left) < 1 ? held : undefined;
      const hold = this.#aim ?? still ?? untrack(() => this.#toHold(before, left));
      this.#aim = undefined;
      void tick().then(() => {
        const rem = source.rem();
        const x = (hold.day - daysBetween(FROM, next.first)) * next.dayWidth * rem;
        scroller.scrollLeft = Math.max(0, x - hold.at);
        this.#held = { day: hold.day, at: hold.at, left: scroller.scrollLeft };
      });
    });
  }

  /** The reader asked for a day themselves ("Today"): no earlier one is held any more. */
  release(): void {
    this.#held = undefined;
    this.#aim = undefined;
  }

  /** The same, of a box that is about to glide to `date`, scrolled there to `to`. */
  aim(date: CalendarDate, to: number, scroller: HTMLElement): void {
    const axis = this.#source.axis();
    const day = daysBetween(FROM, date) + 0.5;
    const x = (day - daysBetween(FROM, axis.first)) * axis.dayWidth * this.#source.rem();
    const left = Math.min(to, Math.max(0, scroller.scrollWidth - scroller.clientWidth));
    this.#held = undefined;
    this.#aim = { day, at: x - left, left, far: Math.abs(scroller.scrollLeft - left) };
  }

  /** Follows a glide to its end, or to where the reader takes the box elsewhere. */
  readonly attach = (scroller: HTMLElement): (() => void) => {
    const follow = (): void => {
      if (!this.#aim) return;
      const far = Math.abs(scroller.scrollLeft - this.#aim.left);
      this.#aim = far >= 1 && far <= this.#aim.far ? { ...this.#aim, far } : undefined;
    };
    const stop = (): void => {
      this.#aim = undefined;
    };
    const offs = [
      on(scroller, 'scroll', follow, { passive: true }),
      on(scroller, 'scrollend', stop, { passive: true }),
    ];
    return () => {
      for (const off of offs) off();
    };
  };

  #toHold(before: Axis, left: number): { day: number; at: number } {
    const { room, rem, today } = this.#source;
    const from = daysBetween(FROM, before.first);
    // Today on the axis that is still drawn, not on the one that is coming.
    const todayDays = daysBetween(before.first, today()) + 0.5;
    const todayAt = todayDays * before.dayWidth * rem() - left;
    if (todayAt >= 0 && todayAt <= room()) return { day: from + todayDays, at: todayAt };
    return { day: from + (left + room() / 2) / rem() / before.dayWidth, at: room() / 2 };
  }
}
