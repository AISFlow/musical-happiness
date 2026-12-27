/**
 * The values the server computes for a board's `formula` and `rollup`
 * properties (`getBoardComputed`), kept by card and by property while the
 * board is open, and shown as text.
 *
 * A computed property stores nothing on its card: what a cell, a card face,
 * a CSV export or the insights show of it is read from here, where the open
 * board puts what it read (`ComputedValues` in `lib/state`). A value that
 * could not be computed for one card is shown as a spreadsheet shows one
 * (`#DIV/0!`); the server's CSV leaves it blank.
 */
import { SvelteMap } from 'svelte/reactivity';

import type { CalendarDate } from './dates.ts';
import {
  displayCalendarDate,
  displayDateTime,
  formatUtcTimestamp,
  type DisplayContext,
} from './format.ts';

/** Why a well-formed formula has no value for a card. */
export type FormulaFault =
  | 'divisionByZero'
  | 'notFinite'
  | 'textTooLong'
  | 'invalidUnit'
  | 'wrongType'
  | 'dateOutOfRange'
  | 'tooManyLinks';

/** A computed value, as the server tells it: a date is a day (`YYYY-MM-DD`) or a moment. */
export type ComputedValue =
  | { type: 'number'; value: number }
  | { type: 'text'; value: string }
  | { type: 'bool'; value: boolean }
  | { type: 'date'; value: { from: string | number } }
  | { type: 'error'; value: FormulaFault };

/** The computed values of a board: by card identifier, by property identifier. */
export type ComputedCards = Readonly<Record<string, Readonly<Record<string, ComputedValue>>>>;

const values = new SvelteMap<string, Readonly<Record<string, ComputedValue>>>();

/** The value of a computed property of a card, once the board's values are read. */
export function computedOf(cardId: string, propertyId: string): ComputedValue | undefined {
  return values.get(cardId)?.[propertyId];
}

/** The number a computed property comes to on a card; none for another type or none read. */
export function computedNumber(cardId: string, propertyId: string): number | undefined {
  const value = computedOf(cardId, propertyId);
  return value?.type === 'number' ? value.value : undefined;
}

/**
 * Keeps the values of a board as read: those of `cards`, in place of those
 * kept before for the cards of `known`, which becomes the cards kept now.
 */
export function keepComputed(cards: ComputedCards, known: Set<string>): void {
  for (const cardId of known) {
    if (!(cardId in cards)) values.delete(cardId);
  }
  known.clear();
  for (const [cardId, properties] of Object.entries(cards)) {
    values.set(cardId, properties);
    known.add(cardId);
  }
}

/** Forgets the values of the cards of `known`: their board is no longer open. */
export function forgetComputed(known: Set<string>): void {
  for (const cardId of known) values.delete(cardId);
  known.clear();
}

const FAULTS: Record<FormulaFault, string> = {
  divisionByZero: '#DIV/0!',
  notFinite: '#NUM!',
  textTooLong: '#LONG!',
  invalidUnit: '#UNIT!',
  wrongType: '#VALUE!',
  dateOutOfRange: '#DATE!',
  tooManyLinks: '#LINKS!',
};

// eslint-disable-next-line svelte/prefer-svelte-reactivity -- a cache of formatters, never shown
const numberFormats = new Map<string, Intl.NumberFormat>();

function formatNumber(value: number, locale: string): string {
  let format = numberFormats.get(locale);
  if (!format) {
    format = new Intl.NumberFormat(locale, { maximumFractionDigits: 6 });
    numberFormats.set(locale, format);
  }
  return format.format(value);
}

/** A computed value as text: a number as the reader's language writes one, a day or a moment on their clock. */
export function displayComputed(value: ComputedValue | undefined, context: DisplayContext): string {
  switch (value?.type) {
    case undefined:
      return '';
    case 'number':
      return formatNumber(value.value, context.locale);
    case 'text':
      return value.value;
    case 'bool':
      return value.value ? '✓' : '✗';
    case 'date': {
      const from = value.value.from;
      return typeof from === 'number'
        ? displayDateTime(from, context)
        : displayCalendarDate(from as CalendarDate, context);
    }
    case 'error':
      return FAULTS[value.value];
  }
}

/**
 * A computed value as one cell of a CSV file: a number as it is, a truth value as
 * `true`/`false`, a day as `YYYY-MM-DD`, a moment in UTC (`YYYY-MM-DDTHH:MM:SSZ`),
 * and an error or empty value blank, as the server writes `board.csv`.
 */
export function exportComputed(value: ComputedValue | undefined): string | number {
  switch (value?.type) {
    case undefined:
    case 'error':
      return '';
    case 'number':
      return value.value;
    case 'text':
      return value.value;
    case 'bool':
      return value.value ? 'true' : 'false';
    case 'date': {
      const from = value.value.from;
      return typeof from === 'number' ? formatUtcTimestamp(from) : from;
    }
  }
}
