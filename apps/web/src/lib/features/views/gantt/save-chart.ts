/**
 * A Gantt chart saved as a file the reader keeps: the rows it shows now, as a
 * picture (an SVG in the colors the theme has) or as rows for a spreadsheet
 * (logic/gantt-export.ts).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { csvBlob, csvText } from '$lib/logic/csv.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import type { Days } from '$lib/logic/dependencies.ts';
import { displayDay } from '$lib/logic/format.ts';
import {
  chartSvg,
  scheduleRows,
  type ChartPaint,
  type ChartPicture,
  type ScheduleRow,
} from '$lib/logic/gantt-export.ts';
import { arrowsOf, edgeKey, xOfDay, type BarBox, type Tick } from '$lib/logic/gantt.ts';
import type { BoardView } from '$lib/logic/wire.ts';
import { fileName, saveBlob } from '$lib/save.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import type { CardLine, GanttChart } from './chart.svelte.ts';
import { lowerLabel, upperLabel } from './names.ts';
import { planWords, type GanttPlan } from './plan.svelte.ts';

export interface ChartToSave {
  board: BoardStore;
  view: BoardView;
  chart: GanttChart;
  plan: GanttPlan;
  today: CalendarDate;
}

/**
 * The colors of the theme as `#rrggbb`: a token may be of any color space, which
 * a picture opened elsewhere may not know, so each is painted once and read back.
 */
function paintOf(root: Element): ChartPaint {
  const surface = document.createElement('canvas');
  [surface.width, surface.height] = [1, 1];
  const context = surface.getContext('2d', { willReadFrequently: true });
  if (!context) throw new Error('the browser has no surface to read the colors of the theme on');
  const style = getComputedStyle(root);
  const read = (token: string): string => {
    // Over the page: a token of the dark theme may let it through.
    for (const layer of ['--background', token]) {
      context.fillStyle = style.getPropertyValue(layer);
      context.fillRect(0, 0, 1, 1);
    }
    const [r = 0, g = 0, b = 0] = context.getImageData(0, 0, 1, 1).data;
    return `#${[r, g, b].map((part) => part.toString(16).padStart(2, '0')).join('')}`;
  };
  return {
    background: read('--background'),
    foreground: read('--foreground'),
    muted: read('--muted-foreground'),
    border: read('--border'),
    primary: read('--primary'),
    primaryForeground: read('--primary-foreground'),
    destructive: read('--destructive'),
  };
}

const titleOf = ({ board, view }: ChartToSave): string =>
  [
    board.board?.title || m['Sidebar.untitled-board'](),
    view.title || m['Sidebar.untitled-view'](),
  ].join(' - ');

const isCut = (box: BarBox | undefined): boolean => Boolean(box?.fromBefore || box?.toAfter);

/** Dates as the CSV has them: whole, with the year, which the axis may not reach. */
const dated = ({ first, last }: Days): string =>
  first === last ? first : m.gantt_days_range({ first, last });

/** The dates of a card the axis cuts, and of where it was; none for one that is drawn whole. */
function cutDates({ chart, plan }: ChartToSave, { id, bar }: CardLine): string {
  const [span, slip] = [chart.placed.span(id), plan.slipOf(id)];
  return [
    span && isCut(bar) ? dated(span) : '',
    slip && isCut(plan.ghostOf(id)) ? m.gantt_svg_baseline({ days: dated(slip.was) }) : '',
  ]
    .filter(Boolean)
    .join(' · ');
}

function pictureOf(saved: ChartToSave): ChartPicture {
  const { board, chart, plan, today } = saved;
  const { axis, scale } = chart;
  const { locale } = board.workspace;
  const named = (ticks: readonly Tick[], label: typeof upperLabel) =>
    ticks.map(({ date, x, width }) => ({ x, width, name: label(axis.zoom, date, locale) }));
  return {
    title: titleOf(saved),
    notes: planWords(plan, (day) => displayDay(day, locale)),
    heading: m['TableComponent.name'](),
    width: axis.width,
    upper: named(scale.upper, upperLabel),
    lower: named(scale.lower, lowerLabel),
    lines: scale.lines,
    todayX: xOfDay(axis, today) + axis.dayWidth / 2,
    rows: chart.lines.map((line) =>
      line.kind === 'group'
        ? { group: line.name }
        : {
            title: line.title,
            box: line.bar,
            milestone: line.milestone && !line.bar.fromBefore && !line.bar.toAfter,
            outlined: plan.isCritical(line.id) === false,
            was: plan.ghostOf(line.id),
            dates: cutDates(saved, line),
          },
    ),
    arrows: arrowsOf(chart.relations, chart.bars, axis.width).map((arrow) => ({
      ...arrow,
      critical: plan.critical && plan.path.criticalEdges.has(edgeKey(arrow)),
    })),
  };
}

/** The cards of the rows; the critical path is told of them whether or not the chart shows it. */
function rowsOf({ chart, plan }: ChartToSave): ScheduleRow[] {
  return chart.cardLines.flatMap(({ id, title, milestone }) => {
    const span = chart.placed.span(id);
    if (!span) return [];
    const { criticalIds, cycleIds, floats } = plan.path;
    return [
      {
        title,
        first: span.first,
        last: span.last,
        milestone,
        critical: plan.related && !cycleIds.has(id) ? criticalIds.has(id) : undefined,
        slack: floats.get(id)?.slack,
        slip: plan.slipOf(id)?.days,
      },
    ];
  });
}

export function saveChart(kind: 'svg' | 'csv', saved: ChartToSave): void {
  const name = fileName(titleOf(saved), `.${kind}`, 'timeline');
  if (kind === 'svg') {
    const svg = chartSvg(pictureOf(saved), paintOf(document.documentElement));
    saveBlob(new Blob([svg], { type: 'image/svg+xml' }), name);
    return;
  }
  const headings = [
    m['default-properties.title'](),
    m.gantt_csv_start(),
    m.gantt_csv_end(),
    m.gantt_csv_duration(),
    m.gantt_milestone_role(),
    m.gantt_csv_critical(),
    m.gantt_csv_slack(),
    m.gantt_csv_slip(),
  ];
  const words = { headings, yes: m.gantt_csv_yes(), no: m.gantt_csv_no() };
  saveBlob(csvBlob(csvText(scheduleRows(rowsOf(saved), words))), name);
}
