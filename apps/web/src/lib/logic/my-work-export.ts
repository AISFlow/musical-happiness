/**
 * The cards of the reader's work as files: rows for a spreadsheet (written by csv.ts, which
 * guards a text a spreadsheet would run) and events for a calendar (written by ics.ts). The
 * words are the caller's, in the reader's language.
 */
import { cardUpdatedAt } from './card-time.ts';
import type { DateValue } from './dates.ts';
import { formatUtcTimestamp } from './format.ts';
import { foldLine, icsCalendar, icsText } from './ics.ts';
import { dueWindow, type DueWindow, type WorkItem, type WorkReader } from './my-work.ts';
import { cardProperty, parseDateValue } from './wire.ts';

export interface ExportWords {
  /** The headings: board, card, status, due date, bucket, assignees, updated. */
  readonly headings: readonly string[];
  readonly boardOf: (item: WorkItem) => string;
  readonly cardOf: (item: WorkItem) => string;
  readonly bucketOf: (window: DueWindow) => string;
  readonly nameOf: (userId: string) => string;
}

/** A heading row and a row a card, in the order given: its day the reader's, its moment in UTC. */
export function workRows(
  items: readonly WorkItem[],
  reader: WorkReader,
  words: ExportWords,
): string[][] {
  const rows = items.map((item) => [
    words.boardOf(item),
    words.cardOf(item),
    item.status?.label ?? '',
    item.dueDay ?? '',
    words.bucketOf(dueWindow(item, reader)),
    item.assignees.map(words.nameOf).join(', '),
    formatUtcTimestamp(cardUpdatedAt(item.card)),
  ]);
  return [[...words.headings], ...rows];
}

const dueValue = ({ card, on }: WorkItem): DateValue =>
  on.due ? parseDateValue(cardProperty(card, on.due.id)) : {};

/** The cards a calendar has a place for. */
export const datedWork = (items: readonly WorkItem[]): WorkItem[] =>
  items.filter((item) => dueValue(item).from !== undefined);

export interface CalendarWords extends Pick<ExportWords, 'boardOf' | 'cardOf'> {
  /** What the calendar is called. */
  readonly name: string;
  readonly hrefOf: (item: WorkItem) => string;
  /** What an event says of its card. */
  readonly about: (item: WorkItem) => string;
}

const EVENT_END = '\r\nEND:VEVENT\r\n';

/**
 * The dated cards as an iCalendar file made at `now`. A card is the same event (`UID`) as in the
 * calendar of its board's view, so that a calendar given both moves it in place of adding it twice.
 */
export function workCalendar(
  items: readonly WorkItem[],
  words: CalendarWords,
  now: number,
): string {
  const dated = datedWork(items);
  const events = dated.map((item) => ({
    uid: `${item.card.id}@fvoci`,
    title: `[${words.boardOf(item)}] ${words.cardOf(item)}`,
    when: dueValue(item),
    url: words.hrefOf(item),
  }));
  // Every event ends in a line of its own, which no text can hold: ics.ts escapes its breaks.
  const parts = icsCalendar(words.name, events, now).split(EVENT_END);
  return parts
    .map((part, at) => {
      const item = dated[at];
      return item ? `${part}\r\n${foldLine(`DESCRIPTION:${icsText(words.about(item))}`)}` : part;
    })
    .join(EVENT_END);
}
