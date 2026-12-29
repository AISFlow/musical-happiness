/**
 * The insights as a CSV file: one table whose rows all have the same columns
 * (RFC 4180), told apart by the first one. The totals and recent completions
 * come first, then the parts of the distribution, the people, the groups that
 * ask for attention, how long the open cards have waited, and a row for each
 * card counted, whose days waited have two columns of their own. A spreadsheet can
 * filter on the section and add up the counts within it, which are numbers;
 * days are written `2026-12-16` in every locale. The file is read far from the
 * dialog: its first row says which cards are counted, and the headers name the
 * date and the person property chosen. `csvText` quotes the texts and guards
 * those a spreadsheet would run as a formula.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { statusOptionOf } from '$lib/logic/card-hierarchy.ts';
import { csvText } from '$lib/logic/csv.ts';
import { dateOfInstant, daysBetween } from '$lib/logic/dates.ts';
import type { ExportCell } from '$lib/logic/properties.ts';
import type { Card, PropertyTemplate } from '$lib/logic/wire.ts';

import type { Aging } from './insights-aging.ts';
import { AGE_MEASURES, bandLabel, measureLabel, staleLabel } from './insights-aging-texts.ts';
import type { AssigneeLoad, Attention, Throughput } from './insights-attention.ts';
import {
  dueDayOf,
  valuesOf,
  type Distribution,
  type InsightsClock,
  type InsightsNames,
} from './insights-math.ts';
import { attentionLabel, flowLines, type Formats } from './insights-texts.ts';

export interface CsvInput {
  /** Which cards are counted, in words: the view's or the whole board's. */
  scope: string;
  cards: readonly Card[];
  /** Whether a card is done, where the board says. */
  done: ((card: Card) => boolean) | undefined;
  /** The board's status, where it is a select. */
  status: PropertyTemplate | undefined;
  due: PropertyTemplate | undefined;
  person: PropertyTemplate | undefined;
  names: InsightsNames;
  clock: InsightsClock;
  throughput: Throughput | undefined;
  attention: Attention | undefined;
  load: AssigneeLoad | undefined;
  distribution: Distribution | undefined;
  /** Where given, the days waited are two more columns. */
  aging?: Aging | undefined;
}

/** One row by its columns; what it does not have is an empty cell. */
interface Row {
  section: string;
  name: string;
  cards: number;
  done?: number | undefined;
  status?: string | undefined;
  assignee?: string | undefined;
  due?: string | undefined;
  daysLeft?: number | undefined;
  attention?: string | undefined;
  /** Whole days since the card's last edit and its making; of a row of several cards, one figure over them. */
  edited?: number | undefined;
  created?: number | undefined;
}

const cells = (row: Row, aged: boolean): ExportCell[] => [
  row.section,
  row.name,
  row.cards,
  row.done ?? '',
  row.status ?? '',
  row.assignee ?? '',
  row.due ?? '',
  row.daysLeft ?? '',
  row.attention ?? '',
  ...(aged ? [row.edited ?? '', row.created ?? ''] : []),
];

/** `label`, and what it is of or read by where that has a name: `Due date (Period)`. */
const named = (label: string, of: string | undefined): string => (of ? `${label} (${of})` : label);

/**
 * How long the open cards have waited: their median and 85th percentile, how many are in
 * each band by either measure, then each group's median and how many of it are stale.
 */
function agingRows({ days, edited, created, property, groups }: Aging): Row[] {
  const title = m.insights_aging();
  const over = (label: string, of: 'p50' | 'p85'): Row => ({
    section: m.insights_kpis(),
    name: named(title, label),
    cards: days.size,
    edited: edited[of],
    created: created[of],
  });
  const bands = AGE_MEASURES.flatMap((measure) =>
    (measure === 'edited' ? edited : created).bands.map(({ id, cardIds }): Row => ({
      section: named(title, measureLabel(measure)),
      name: bandLabel(id),
      cards: cardIds.length,
    })),
  );
  const medians = groups.map(({ label, count, median }): Row => ({
    section: named(m.insights_aging_median(), property?.name),
    name: label,
    cards: count,
    edited: median,
  }));
  const stale = groups.map((group): Row => ({
    section: named(staleLabel(), property?.name),
    name: group.label,
    cards: group.stale.length,
  }));
  return [
    over(m.insights_stat_median(), 'p50'),
    over(m.insights_aging_p85(), 'p85'),
    ...bands,
    ...medians,
    ...stale,
  ];
}

/** The rows of the counts: the totals, the recent completions, and every part that is counted. */
function countRows(input: CsvInput, format: Formats): Row[] {
  const { scope, cards, done, throughput, attention, load, distribution } = input;
  const finished = new Set(done ? cards.filter(done).map((card) => card.id) : []);
  const summary = m.insights_kpis();
  const rows: Row[] = [
    {
      section: summary,
      name: m.insights_report_scope({ scope }),
      cards: cards.length,
      done: done && finished.size,
    },
  ];
  if (throughput) {
    // The first line is the share done, which the totals' row holds.
    for (const { label, detail, count } of flowLines(throughput, format).slice(1)) {
      rows.push({ section: summary, name: named(label, detail), cards: count, done: count });
    }
  }
  for (const bucket of distribution?.buckets ?? []) {
    rows.push({
      section: distribution?.property.name ?? '',
      name: bucket.label,
      cards: bucket.cardIds.length,
      done: done && bucket.cardIds.filter((id) => finished.has(id)).length,
    });
  }
  for (const row of load?.rows ?? []) {
    rows.push({
      section: named(m.insights_load(), load?.person.name),
      name: row.label,
      cards: row.open.length + row.done.length,
      done: row.done.length,
    });
  }
  for (const group of attention?.groups ?? []) {
    rows.push({
      section: m.insights_risk(),
      name: attentionLabel(group.id),
      cards: group.cards.length,
      done: 0,
    });
  }
  return rows;
}

/** A row for each card counted, in the order given. */
function cardRows(input: CsvInput): Row[] {
  const { cards, done, status, due, person, names, clock, attention, aging } = input;
  const today = dateOfInstant(clock.nowMs, clock.timeZone);
  const reasons = new Map<string, string[]>();
  for (const group of attention?.groups ?? []) {
    for (const { id } of group.cards) {
      reasons.set(id, [...(reasons.get(id) ?? []), attentionLabel(group.id)]);
    }
  }
  return cards.map((card) => {
    const day = due && dueDayOf(card, due.id, clock.timeZone);
    return {
      section: m.insights_card(),
      name: card.title,
      cards: 1,
      done: done && Number(done(card)),
      status: statusOptionOf(card, status)?.label,
      assignee: person && valuesOf(card, person).map(names.person).join(', '),
      due: day,
      daysLeft: day && daysBetween(today, day),
      attention: reasons.get(card.id)?.join(', '),
      ...aging?.days.get(card.id),
    };
  });
}

/** The text of the file, its byte order mark first. */
export function insightsCsv(input: CsvInput, format: Formats): string {
  const { due, person, aging } = input;
  const headers = [
    m.insights_csv_section(),
    m.insights_csv_name(),
    m.insights_count(),
    m.insights_kpi_completed(),
    m.insights_csv_status(),
    named(m.insights_assignee(), person?.name),
    named(m.insights_deadline_property(), due?.name),
    named(m.insights_csv_days_left(), due?.name),
    m.insights_risk(),
    ...(aging ? [m.insights_csv_days_edited(), m.insights_csv_days_created()] : []),
  ];
  const rows = [
    ...countRows(input, format),
    ...(aging ? agingRows(aging) : []),
    ...cardRows(input),
  ];
  return csvText([headers, ...rows.map((row) => cells(row, aging !== undefined))]);
}
