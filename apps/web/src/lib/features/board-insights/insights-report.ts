/**
 * The insights as a Markdown report: the headline counts as a list, how much
 * is done, the open cards that ask for attention by name, and a table for
 * each of the distribution, the workload, the deadlines and the numbers the
 * board has. What a reader typed (a card's title, an option's
 * label) goes into a cell with its pipes escaped and its lines joined, so
 * that no label breaks a table; a heading's words (a board's title, a
 * property's name) are joined on one line as well, and a `#` at their end is
 * escaped, as Markdown would take it for the heading's closing mark.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import type {
  AssigneeLoad,
  Attention,
  AttentionCard,
  AttentionGroup,
  Throughput,
} from './insights-attention.ts';
import {
  workloadStatuses,
  type Distribution,
  type Horizon,
  type Kpis,
  type Workload,
} from './insights-math.ts';
import type { NumberLine, NumberStats } from './insights-stats.ts';
import {
  attentionLabel,
  flowLines,
  horizonLabel,
  kpiTiles,
  loadLabel,
  type Formats,
} from './insights-texts.ts';

/** The cards of one group a report names; how many more there are is said under them. */
export const LISTED_MAX = 20;

/** The numbers of one number property: over all the cards, and per part of the distribution. */
export interface NumbersReport {
  name: string;
  overall: NumberStats;
  lines: NumberLine[];
}

export interface ReportInput {
  board: string;
  scope: string;
  /** The reader's today, as it is written. */
  today: string;
  kpis: Kpis;
  throughput?: Throughput | undefined;
  attention?: Attention | undefined;
  load?: AssigneeLoad | undefined;
  /** By the board's status, where `distribution` is by another property. */
  status?: Distribution | undefined;
  distribution?: Distribution | undefined;
  workload?: Workload | undefined;
  horizon?: Horizon | undefined;
  numbers?: NumbersReport | undefined;
}

/** `text` as it can stand in a cell of a Markdown table. */
export function cell(text: string): string {
  return text
    .replace(/\\/g, '\\\\')
    .replace(/\|/g, '\\|')
    .replace(/\s*[\r\n]+\s*/g, ' ')
    .trim();
}

/**
 * `text` as the words of a heading: as in a cell, and a run of `#` at its end
 * escaped, so that `Release #` or `C#` keeps its `#`.
 */
export function heading(text: string): string {
  return cell(text).replace(/#+$/, (run) => run.replaceAll('#', '\\#'));
}

/** A Markdown table; the columns `numeric` names are aligned to the right. */
export function markdownTable(
  headers: readonly string[],
  rows: readonly (readonly string[])[],
  numeric: readonly number[] = [],
): string {
  const line = (cells: readonly string[]): string => `| ${cells.map(cell).join(' | ')} |`;
  const rule = headers.map((_, at) => (numeric.includes(at) ? '---:' : '---'));
  return [line(headers), `| ${rule.join(' | ')} |`, ...rows.map(line)].join('\n');
}

/** A line of a list: its name, its value, and what it is of. */
const item = (line: { label: string; value: string; detail?: string | undefined }): string =>
  `- ${line.label}: ${line.value}${line.detail ? ` (${line.detail})` : ''}`;

function throughputSection(throughput: Throughput, format: Formats): string {
  const lines = flowLines(throughput, format).map((line) =>
    item({ ...line, detail: line.detail && cell(line.detail) }),
  );
  return `## ${m.insights_flow()}\n\n${lines.join('\n')}`;
}

/** The day a card is due and how far off it is: `Dec 13, 2026 (3 days ago)`. */
export const dueText = ({ due, daysLeft }: AttentionCard, format: Formats): string =>
  due === undefined || daysLeft === undefined
    ? ''
    : `${format.day(due)} (${format.daysAway(daysLeft)})`;

/** The cards of a group by name, with the columns the board has; none for an empty group. */
function groupTable(group: AttentionGroup, attention: Attention, format: Formats): string[] {
  if (group.cards.length === 0) return [];
  const { due, person } = attention;
  const headers = [m.insights_card(), due?.name, person?.name].flatMap((name) => name ?? []);
  const rows = group.cards
    .slice(0, LISTED_MAX)
    .map((card) => [
      card.title || m['KanbanCard.untitled'](),
      ...(due ? [dueText(card, format)] : []),
      ...(person ? [card.people.join(', ')] : []),
    ]);
  const more = group.cards.length - rows.length;
  return [
    `### ${attentionLabel(group.id)}`,
    markdownTable(headers, rows),
    ...(more > 0 ? [m.insights_risk_more({ count: format.count(more) })] : []),
  ];
}

function attentionSection(attention: Attention, format: Formats): string {
  const counts = attention.groups.map((group) =>
    item({ label: attentionLabel(group.id), value: format.count(group.cards.length) }),
  );
  return [
    `## ${m.insights_risk()}`,
    m.insights_risk_lead({
      count: format.count(attention.flagged),
      open: format.count(attention.open),
    }),
    counts.join('\n'),
    ...attention.groups.flatMap((group) => groupTable(group, attention, format)),
  ].join('\n\n');
}

function loadSection(load: AssigneeLoad, format: Formats): string {
  const rows = load.rows.map((row) => [
    row.label,
    format.count(row.open.length),
    format.count(row.done.length),
  ]);
  return [
    `## ${heading(`${m.insights_load()}: ${load.person.name}`)}`,
    markdownTable([load.person.name, loadLabel('open'), loadLabel('done')], rows, [1, 2]),
  ].join('\n\n');
}

function distributionSection(distribution: Distribution, format: Formats): string {
  const rows = distribution.buckets.map((bucket) => [
    bucket.label,
    format.count(bucket.cardIds.length),
    format.percent(distribution.total === 0 ? 0 : bucket.cardIds.length / distribution.total),
  ]);
  return [
    `## ${heading(`${m.insights_distribution()}: ${distribution.property.name}`)}`,
    markdownTable([m.insights_value(), m.insights_count(), m.insights_share()], rows, [1, 2]),
  ].join('\n\n');
}

function workloadSection(workload: Workload, format: Formats): string {
  const statuses = workloadStatuses(workload);
  const headers = [workload.person.name, m.insights_count(), ...statuses.map((one) => one.label)];
  const rows = workload.rows.map((row) => {
    const counts = new Map(row.segments.map((segment) => [segment.key, segment.cardIds.length]));
    return [
      row.label,
      format.count(row.cardIds.length),
      ...statuses.map((one) => format.count(counts.get(one.key) ?? 0)),
    ];
  });
  const title = workload.status
    ? `${workload.person.name} × ${workload.status.name}`
    : workload.person.name;
  return [
    `## ${heading(`${m.insights_workload()}: ${title}`)}`,
    markdownTable(
      headers,
      rows,
      headers.map((_, at) => at).filter((at) => at > 0),
    ),
  ].join('\n\n');
}

function horizonSection(horizon: Horizon, format: Formats): string {
  const rows = horizon.buckets.map((bucket) => [
    horizonLabel(bucket.key),
    format.count(bucket.cardIds.length),
  ]);
  const parts = [
    `## ${heading(`${m.insights_deadlines()}: ${horizon.property.name}`)}`,
    markdownTable([m.insights_deadline_property(), m.insights_count()], rows, [1]),
  ];
  if (horizon.doneLeftOut > 0) {
    parts.push(m.insights_deadlines_done({ count: format.count(horizon.doneLeftOut) }));
  }
  return parts.join('\n\n');
}

/** The cells of one line of the numbers' table, after its name. */
export function statCells(stats: NumberStats, format: Formats): string[] {
  const iqr = stats.count === 0 ? '—' : `${format.number(stats.p25)}–${format.number(stats.p75)}`;
  return [
    format.count(stats.count),
    format.count(stats.missing),
    stats.count === 0 ? '—' : format.number(stats.sum),
    format.number(stats.mean),
    format.number(stats.median),
    iqr,
    format.number(stats.min),
    format.number(stats.max),
  ];
}

/** The headers of the numbers' table. */
export function statHeaders(): string[] {
  return [
    m.insights_stat_group(),
    m.insights_stat_count(),
    m.insights_stat_missing(),
    m.insights_stat_sum(),
    m.insights_stat_mean(),
    m.insights_stat_median(),
    m.insights_stat_iqr(),
    m.insights_stat_min(),
    m.insights_stat_max(),
  ];
}

function numbersSection(numbers: NumbersReport, format: Formats): string {
  const rows = [
    [m.insights_all_cards(), ...statCells(numbers.overall, format)],
    ...numbers.lines.map((line) => [line.label, ...statCells(line.stats, format)]),
  ];
  return [
    `## ${heading(`${m.insights_numbers()}: ${numbers.name}`)}`,
    markdownTable(statHeaders(), rows, [1, 2, 3, 4, 5, 6, 7, 8]),
  ].join('\n\n');
}

/** The whole report, ending with a newline. */
export function markdownReport(input: ReportInput, format: Formats): string {
  const kpis = kpiTiles(input.kpis, format).map(item);
  const sections = [
    `# ${heading(m.insights_report_title({ board: input.board }))}`,
    [
      m.insights_report_scope({ scope: input.scope }),
      m.insights_report_today({ date: input.today }),
    ].join(' · '),
    `## ${m.insights_kpis()}\n\n${kpis.join('\n')}`,
  ];
  if (input.throughput) sections.push(throughputSection(input.throughput, format));
  if (input.attention) sections.push(attentionSection(input.attention, format));
  if (input.load) sections.push(loadSection(input.load, format));
  if (input.status) sections.push(distributionSection(input.status, format));
  if (input.distribution) sections.push(distributionSection(input.distribution, format));
  if (input.workload) sections.push(workloadSection(input.workload, format));
  if (input.horizon) sections.push(horizonSection(input.horizon, format));
  if (input.numbers) sections.push(numbersSection(input.numbers, format));
  return `${sections.join('\n\n')}\n`;
}
