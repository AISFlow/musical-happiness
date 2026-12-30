/**
 * The words and numbers the insights show, shared by the dialog and the
 * Markdown report so that both say the same: the reader's locale formats
 * every number (`Intl.NumberFormat`), and a number that is not there (the
 * mean of no values) is a dash.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { isGone, userDisplayName, type UserNames } from '$lib/logic/users.ts';

import {
  DUE_SOON_DAYS,
  type Attention,
  type AttentionId,
  type Throughput,
} from './insights-attention.ts';
import type { HorizonId, InsightsNames, Kpis } from './insights-math.ts';

/** How the insights write a count, a share, any other number, a span of days, a day and how far off it is. */
export interface Formats {
  count: (value: number) => string;
  percent: (ratio: number) => string;
  number: (value: number) => string;
  /** `4.5 days`, `1 day`. */
  days: (value: number) => string;
  /** `Dec 13, 2026`: always with its year, so that it reads the same whenever it is read. */
  day: (date: CalendarDate) => string;
  /** `3 days ago`, `today`, `in 2 days`. */
  daysAway: (days: number) => string;
}

const DASH = '—';

/** The formats of `locale`; a number that is not finite is a dash, but for an infinite sum. */
export function formatsOf(locale: string): Formats {
  const count = new Intl.NumberFormat(locale, { maximumFractionDigits: 0 });
  const percent = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 });
  const number = new Intl.NumberFormat(locale, { maximumFractionDigits: 2 });
  const days = new Intl.NumberFormat(locale, {
    style: 'unit',
    unit: 'day',
    unitDisplay: 'long',
    maximumFractionDigits: 1,
  });
  const day = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeZone: 'UTC' });
  const away = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
  return {
    count: (value) => (Number.isFinite(value) ? count.format(value) : DASH),
    percent: (ratio) => (Number.isFinite(ratio) ? percent.format(ratio) : DASH),
    number: (value) => (Number.isNaN(value) ? DASH : number.format(value)),
    days: (value) => (Number.isFinite(value) ? days.format(value) : DASH),
    day: (date) => day.format(Date.parse(date)),
    daysAway: (days) => away.format(days, 'day'),
  };
}

/**
 * The words for what has no name of its own, and a person as a person
 * property shows them (`userOf` finds them among the users the reader
 * knows): by their name, as deleted where the account is gone, as unknown
 * where the reader does not know them (the reader of a public link).
 */
export function namesOf(userOf: (userId: string) => UserNames | undefined): InsightsNames {
  return {
    person: (userId) => {
      const user = userOf(userId);
      if (!user) return m['centerPanel.unknown-user']();
      return isGone(user) ? m.people_deleted_user() : userDisplayName(user);
    },
    noValue: m.insights_no_value(),
    unassigned: m.insights_unassigned(),
    checked: m.insights_checked(),
    unchecked: m.insights_unchecked(),
  };
}

/** The name of a part of the deadlines' horizon. */
export function horizonLabel(id: HorizonId): string {
  switch (id) {
    case 'overdue':
      return m.insights_horizon_overdue();
    case 'today':
      return m.insights_horizon_today();
    case 'thisWeek':
      return m.insights_horizon_this_week();
    case 'next30':
      return m.insights_horizon_next30();
    case 'later':
      return m.insights_horizon_later();
    case 'noDate':
      return m.insights_horizon_no_date();
  }
}

/** The name of a group of the open cards that ask for attention. */
export function attentionLabel(id: AttentionId): string {
  switch (id) {
    case 'overdue':
      return m.insights_horizon_overdue();
    case 'dueSoon':
      return m.insights_risk_soon({ days: String(DUE_SOON_DAYS) });
    case 'unassigned':
      return m.insights_risk_unassigned();
  }
}

/** What one of a person's two bars counts: their open cards, or those done. */
export const loadLabel = (part: 'open' | 'done'): string =>
  part === 'open' ? m.insights_load_open() : m.insights_kpi_completed();

/**
 * What the attention is read by, named as the fields it is chosen in are:
 * "Due date: Period · Person: Owner".
 */
export const readBy = ({ due, person }: Pick<Attention, 'due' | 'person'>): string =>
  [
    ...(due ? [`${m.insights_deadline_property()}: ${due.name}`] : []),
    ...(person ? [`${m.insights_workload_person()}: ${person.name}`] : []),
  ].join(' · ');

/** One line of the throughput: its name, its value, and what it is of or read by. */
export interface FlowLine {
  key: string;
  label: string;
  /** The done cards it counts, which `value` says in words or as a share. */
  count: number;
  value: string;
  detail?: string | undefined;
}

/**
 * The share done, then the completions of each recent span, named for what they
 * are read by, then the done cards the spans could not count, where there are.
 */
export function flowLines(throughput: Throughput, format: Formats): FlowLine[] {
  const { total, done, recent } = throughput;
  const { by, undated } = recent;
  const lines: FlowLine[] = [
    {
      key: 'rate',
      label: m.insights_flow_rate(),
      count: done,
      value: format.percent(total === 0 ? 0 : done / total),
      detail: m.insights_kpi_of({ part: format.count(done), whole: format.count(total) }),
    },
    ...recent.spans.map(({ days, count }) => ({
      key: `last-${String(days)}`,
      label: by
        ? m.insights_flow_completed({ days: format.count(days) })
        : m.insights_flow_changed({ days: format.count(days) }),
      count,
      value: format.count(count),
      detail: by ? m.insights_flow_by({ property: by.name }) : m.insights_flow_by_change(),
    })),
  ];
  if (by && undated > 0) {
    lines.push({
      key: 'undated',
      label: m.insights_flow_undated({ property: by.name }),
      count: undated,
      value: format.count(undated),
    });
  }
  return lines;
}

/** One headline count as it is shown: its name, its value, and what it is of. */
export interface KpiTile {
  key: 'total' | 'completed' | 'overdue' | 'unassigned' | 'subcards' | 'checklist';
  label: string;
  value: string;
  detail?: string | undefined;
}

/** The headline counts the board has, in order; none it cannot count. */
export function kpiTiles(kpis: Kpis, format: Formats): KpiTile[] {
  const of = (part: number, whole: number): string =>
    m.insights_kpi_of({ part: format.count(part), whole: format.count(whole) });
  const tiles: KpiTile[] = [
    { key: 'total', label: m.insights_kpi_total(), value: format.count(kpis.total) },
  ];
  if (kpis.completed) {
    tiles.push({
      key: 'completed',
      label: m.insights_kpi_completed(),
      value: format.percent(kpis.completed.ratio),
      detail: of(kpis.completed.count, kpis.total),
    });
  }
  if (kpis.overdue !== undefined) {
    tiles.push({
      key: 'overdue',
      label: m.insights_kpi_overdue(),
      value: format.count(kpis.overdue),
    });
  }
  if (kpis.unassigned !== undefined) {
    tiles.push({
      key: 'unassigned',
      label: m.insights_kpi_unassigned(),
      value: format.count(kpis.unassigned),
    });
  }
  if (kpis.subcards) {
    const { total, done } = kpis.subcards;
    tiles.push(
      done === undefined
        ? { key: 'subcards', label: m.insights_kpi_subcards_count(), value: format.count(total) }
        : {
            key: 'subcards',
            label: m.insights_kpi_subcards(),
            value: format.percent(done / total),
            detail: of(done, total),
          },
    );
  }
  if (kpis.checklist) {
    const { total, done } = kpis.checklist;
    tiles.push({
      key: 'checklist',
      label: m.insights_kpi_checklist(),
      value: format.percent(done / total),
      detail: of(done, total),
    });
  }
  return tiles;
}
