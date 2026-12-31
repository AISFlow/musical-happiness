/**
 * "Change date" of a card on the calendar (`DayPicker`): the card, its line the picker hangs
 * by, and where the focus goes once the picker has closed: back to the card's menu, else to
 * the picked day, else (a card still without a date) to "No date".
 */
import { tick } from 'svelte';

import type { CalendarDate } from '$lib/logic/dates.ts';

interface Hooks {
  /** What is drawn of the calendar. */
  body: () => HTMLElement | undefined;
  /** The picker is about to open: what else lies over the calendar gives way. */
  onopen: () => void;
  select: (date: CalendarDate) => void;
  focusDay: () => void;
  focusUndated: () => void;
}

export class DateChange {
  readonly #hooks: Hooks;
  cardId = $state<string | undefined>(undefined);
  open = $state(false);
  line = $state<HTMLElement | null>(null);

  constructor(hooks: Hooks) {
    this.#hooks = hooks;
  }

  readonly start = (cardId: string, line: HTMLElement | undefined): void => {
    this.line = line && this.#hooks.body()?.contains(line) ? line : null;
    this.#hooks.onopen();
    this.cardId = cardId;
    void tick().then(() => {
      this.open = true;
    });
  };

  readonly moved = async (date: CalendarDate): Promise<void> => {
    const onDay = this.#hooks.body()?.contains(document.activeElement) ?? false;
    this.#hooks.select(date);
    await tick();
    if (onDay) this.#hooks.focusDay();
  };

  readonly closed = async (dated: boolean): Promise<void> => {
    await tick();
    const back = this.line?.isConnected
      ? this.line.querySelector<HTMLElement>('[data-card-menu]')
      : null;
    this.line = null;
    if (back) back.focus();
    else if (dated) this.#hooks.focusDay();
    else this.#hooks.focusUndated();
  };
}
