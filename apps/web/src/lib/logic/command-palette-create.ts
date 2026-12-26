/**
 * What the palette makes from anywhere: a card, a page of a wiki, an entry of a
 * journal, an expense of a trip. Where each can go, what is still missing of
 * what was typed, and the values it is written with. A diary is none of them:
 * the kinds are named one by one, and no other is ever offered.
 */
import { parseCalendarDate } from './dates.ts';
import { duePropertyOf } from './recurrence.ts';
import { newExpenseDay } from './trip-expense-summary.ts';
import { isValidTripCurrency, parseMoney } from './trip-settle.ts';
import { formatDateValue, type Container, type ContainerKind, type PropertyValue } from './wire.ts';

export const CREATE_KINDS = ['card', 'page', 'journal_entry', 'expense'] as const;
export type CreateKind = (typeof CREATE_KINDS)[number];

/** The kind of container each is made in. */
const MADE_IN = {
  card: 'board',
  page: 'wiki',
  journal_entry: 'journal',
  expense: 'trip',
} as const satisfies Record<CreateKind, ContainerKind>;

/** What was typed of the thing to make, as it stands in the fields. */
export interface CreateDraft {
  title: string;
  /** `YYYY-MM-DD`: when a card is due, or the day of an expense. Empty for none. */
  date: string;
  /** What an entry says. */
  note: string;
  amount: string;
  currency: string;
}

export const EMPTY_DRAFT: Readonly<CreateDraft> = {
  title: '',
  date: '',
  note: '',
  amount: '',
  currency: '',
};

/** The field that keeps a draft from being written; `note` for one too long. */
export type DraftProblem = 'title' | 'entry' | 'note' | 'date' | 'amount' | 'currency';

/**
 * The most a note may hold: a body the server stores has 100,000 nodes, the
 * document and two for each line, and 8 MiB, which this much text of any
 * script is within, with what is written around that many lines.
 */
export const NOTE_MAX_LINES = 49_999;
export const NOTE_MAX_CHARS = 1_000_000;

/** The lines of a note, each a paragraph of what is made of it; the empty ones left out. */
export function noteLines(note: string): string[] {
  return note
    .split(/\r?\n/)
    .map((line) => line.trimEnd())
    .filter((line) => line !== '');
}

/**
 * The containers one of `kind` can be made in, each once in the order given,
 * the one shown first. Only of the workspace shown, and no template.
 */
export function createTargets(
  kind: CreateKind,
  containers: readonly Container[],
  at: { workspaceId: string | undefined; shownId: string | undefined },
): Container[] {
  const targets = new Map<string, Container>();
  for (const one of containers) {
    if (one.kind !== MADE_IN[kind] || one.workspaceId !== at.workspaceId) continue;
    if (one.isTemplate || one.deletedAt !== undefined) continue;
    targets.set(one.id, one);
  }
  const shown = at.shownId === undefined ? undefined : targets.get(at.shownId);
  const rest = [...targets.values()].filter((one) => one !== shown);
  return shown ? [shown, ...rest] : rest;
}

/** The currency as it is written: a code in capitals. */
const codeOf = (draft: CreateDraft): string => draft.currency.trim().toUpperCase();

export function draftProblem(kind: CreateKind, draft: CreateDraft): DraftProblem | undefined {
  const untitled = draft.title.trim() === '';
  if (kind === 'journal_entry') {
    if (untitled && draft.note.trim() === '') return 'entry';
    const long =
      draft.note.length > NOTE_MAX_CHARS || noteLines(draft.note).length > NOTE_MAX_LINES;
    return long ? 'note' : undefined;
  }
  if (untitled) return 'title';
  const dated = parseCalendarDate(draft.date) !== undefined;
  if (kind === 'card') return draft.date === '' || dated ? undefined : 'date';
  if (kind === 'page') return undefined;
  if (!isValidTripCurrency(codeOf(draft))) return 'currency';
  if (parseMoney(draft.amount, codeOf(draft)) === undefined) return 'amount';
  return dated ? undefined : 'date';
}

/** The values a card starts with: its due date, on a board that has a date property. */
export function cardValues(board: Container, draft: CreateDraft): Record<string, PropertyValue> {
  const due = duePropertyOf(board);
  const date = parseCalendarDate(draft.date);
  const value = date === undefined ? undefined : formatDateValue({ from: { date } });
  return due && value ? { [due.id]: value } : {};
}

/** The expense as the server takes it; undefined while something is missing (`draftProblem`). */
export function expenseOf(
  draft: CreateDraft,
): { title: string; amountMinor: number; currency: string; expenseDate: string } | undefined {
  const currency = codeOf(draft);
  const amountMinor = parseMoney(draft.amount, currency);
  if (amountMinor === undefined || draftProblem('expense', draft)) return undefined;
  return { title: draft.title.trim(), amountMinor, currency, expenseDate: draft.date };
}

/** The day a new expense starts on: as in the trip itself, or today for one without dates. */
export function expenseDay(
  trip: { startDate?: string | null; endDate?: string | null },
  today: string,
): string {
  const { startDate, endDate } = trip;
  return newExpenseDay({
    openDay: undefined,
    today,
    startDate,
    endDate,
    firstDay: startDate ?? today,
  });
}
