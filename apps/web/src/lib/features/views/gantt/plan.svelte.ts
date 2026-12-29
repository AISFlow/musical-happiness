/**
 * What a reader lays over a Gantt chart to judge its plan: the critical path,
 * and how far the cards have slipped from a baseline they took. Neither is the
 * view's: nobody else sees them, and the server is told of neither.
 *
 * The baseline is remembered on the device for the reader, the workspace, the
 * board and the view (lib/state/view-looks.ts), gone when they sign out. A
 * reader without an account, a private window, a full storage or a very large
 * board keeps it for the visit, which the row above the chart says (`forVisit`).
 */
import { readStoredJson } from '$lib/device-storage.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { spansOf } from '$lib/logic/calendar.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { relationEdges, type Days } from '$lib/logic/dependencies.ts';
import {
  movedFrom,
  parseBaseline,
  slipsOf,
  slipSummary,
  storedBaseline,
  takeBaseline,
  type Baseline,
  type Slip,
  type SlipSummary,
} from '$lib/logic/gantt-baseline.ts';
import {
  criticalPathOf,
  longestPath,
  type CriticalPath,
  type PlannedBar,
} from '$lib/logic/gantt-critical-path.ts';
import { barBox, type BarBox } from '$lib/logic/gantt.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { keepLook, lookKey } from '$lib/state/view-looks.ts';

import type { GanttChart } from './chart.svelte.ts';

export interface PlanSource {
  board: BoardStore;
  viewId: string;
  chart: () => GanttChart;
  /** Today on the reader's calendar. */
  today: () => CalendarDate;
}

/** A baseline among a reader's ways of looking at a view. */
const BASELINE_LOOK = 'gantt-baseline';

/**
 * What the device did not do, by the key it would be under, for the visit: the
 * baselines it did not keep, and `undefined` for one that was cleared and that
 * it did not let go of.
 */
// eslint-disable-next-line svelte/prefer-svelte-reactivity -- read as a view is opened, never rendered
const unkept = new Map<string, Baseline | undefined>();

export class GanttPlan {
  readonly #source: PlanSource;
  readonly #reader: string | undefined;
  /** What the baseline is of, and the key it is kept under. */
  readonly #part: string;
  readonly #key: string;
  /** The reader asked for the critical path; for the visit. */
  #asked = $state(false);
  #taken = $state.raw<Baseline | undefined>(undefined);
  /** The device did not keep the baseline. */
  #lost = $state(false);

  /** To be made once a view: the baseline of another is another. */
  constructor(source: PlanSource) {
    this.#source = source;
    const { workspace, boardId } = source.board;
    this.#reader = workspace.me?.id;
    this.#part = `${workspace.info?.id ?? ''}:${boardId}:${source.viewId}`;
    this.#key = lookKey(this.#reader ?? '', BASELINE_LOOK, this.#part);
    if (unkept.has(this.#key)) {
      this.#taken = unkept.get(this.#key);
      this.#lost = this.#taken !== undefined;
    } else if (this.#reader) this.#taken = parseBaseline(readStoredJson(this.#key));
  }

  // ------------------------------------------------------- critical path

  /** The view reads dependencies: there is a path to look for. */
  readonly related = $derived.by(() => this.#source.chart().dependency !== undefined);
  readonly critical = $derived.by(() => this.#asked && this.related);

  readonly setCritical = (next: boolean): void => {
    this.#asked = next;
  };

  /** Worked out only once something asks for it. */
  readonly path = $derived.by<CriticalPath>(() => {
    const { dependency, scheduled, relations } = this.#source.chart();
    const edges = dependency ? relationEdges(scheduled, dependency.id) : [];
    return criticalPathOf(this.#bars(), edges, relations.loopCards);
  });

  /** The cards of the view that have days, those under a collapsed parent too. */
  #bars(): PlannedBar[] {
    const { scheduled, placed } = this.#source.chart();
    return scheduled.flatMap((card) => placed.span(card.id) ?? []);
  }

  /** How many days the longest of the critical paths reaches over, as the chart draws it. */
  readonly criticalDays = $derived.by(() =>
    longestPath(this.path.paths, (id) => this.#source.chart().placed.span(id)),
  );

  /** Whether a card is on the critical path; undefined while the path is not shown. */
  isCritical(cardId: string): boolean | undefined {
    return this.critical ? this.path.criticalIds.has(cardId) : undefined;
  }

  // ------------------------------------------------------------ baseline

  /** The property the chart is placed by, as a baseline names it. */
  readonly #property = $derived.by(() => this.#source.chart().template?.id ?? '');

  /** The baseline of what the chart is placed by now; one of another property waits for it. */
  readonly baseline = $derived.by<Baseline | undefined>(() =>
    this.#taken?.property === this.#property ? this.#taken : undefined,
  );

  readonly forVisit = $derived.by(() => this.#lost && this.baseline !== undefined);

  /** For each card of the baseline that still has days, how far it has slipped. */
  readonly #slips = $derived.by<ReadonlyMap<string, Slip>>(() =>
    slipsOf(this.baseline, this.baseline ? this.#bars() : []),
  );

  readonly slipped = $derived.by<SlipSummary>(() => slipSummary(this.#slips.values()));
  /** How many cards of the view are in the baseline at all: with none, nothing is said to be as it was. */
  readonly compared = $derived.by(() => this.#slips.size);
  /** The cards of the view that had days in the baseline and have none now. */
  readonly undated = $derived.by(() => {
    const { undated } = this.#source.chart().placed;
    return undated.filter((card) => this.baseline?.days.has(card.id)).length;
  });

  /** The days the moved cards were on: the axis shows them where it has room. */
  readonly movedFrom = $derived.by<Days[]>(() => movedFrom(this.#slips.values()));

  /**
   * The days of every card of the board are taken, those a filter hides now
   * too: another filter is not another plan.
   */
  readonly take = (): void => {
    const { board, today } = this.#source;
    const { template } = this.#source.chart();
    const { spans } = spansOf(board.realCards, template, board.workspace.regional.timeZone);
    this.#keep(takeBaseline(spans, this.#property, today()));
  };

  readonly clear = (): void => {
    this.#keep(undefined);
  };

  #keep(baseline: Baseline | undefined): void {
    const stored = baseline && storedBaseline(baseline);
    const kept =
      stored !== undefined &&
      keepLook(this.#reader, BASELINE_LOOK, this.#part, JSON.stringify(stored));
    // One kept before would be back in place of this one, or of none.
    const gone = !kept && keepLook(this.#reader, BASELINE_LOOK, this.#part, null);
    if (kept || (gone && !baseline)) unkept.delete(this.#key);
    else unkept.set(this.#key, baseline);
    this.#taken = baseline;
    this.#lost = baseline !== undefined && !kept;
  }

  slipOf(cardId: string): Slip | undefined {
    return this.#slips.get(cardId);
  }

  /** Where a card that has moved lay in the baseline. */
  ghostOf(cardId: string): BarBox | undefined {
    const slip = this.#slips.get(cardId);
    return slip?.moved ? barBox(this.#source.chart().axis, slip.was) : undefined;
  }

  // --------------------------------------------------------------- words

  /** What the name of a bar says of the card's place in the plan. */
  readonly notes = (cardId: string): string[] => {
    const notes: string[] = [];
    const float = this.critical ? this.path.floats.get(cardId) : undefined;
    if (float) {
      notes.push(
        float.slack > 0 ? m.gantt_slack_note({ days: float.slack }) : m.gantt_critical_note(),
      );
    }
    const slip = this.#slips.get(cardId);
    if (slip && slip.days > 0) notes.push(m.gantt_slip_late({ days: slip.days }));
    else if (slip && slip.days < 0) notes.push(m.gantt_slip_early({ days: -slip.days }));
    else if (slip?.moved) notes.push(m.gantt_slip_start());
    return notes;
  };
}

/** What the plan says above the chart, a part each, in the reader's language. */
export function planWords(plan: GanttPlan, dayName: (day: CalendarDate) => string): string[] {
  const words: string[] = [];
  if (plan.critical) {
    const { criticalIds, cycleIds } = plan.path;
    if (criticalIds.size === 0) {
      // Where all that is linked is on loops, the count of them says why there is no path.
      if (cycleIds.size === 0) words.push(m.gantt_critical_none());
    } else {
      words.push(m.gantt_critical_count({ count: criticalIds.size }));
      words.push(m.gantt_critical_span({ days: plan.criticalDays }));
    }
    if (cycleIds.size > 0) words.push(m.gantt_critical_loops({ count: cycleIds.size }));
  }
  if (plan.baseline) {
    const { late, mostLate, early, mostEarly } = plan.slipped;
    words.push(m.gantt_baseline_taken({ day: dayName(plan.baseline.takenOn) }));
    if (late > 0) words.push(m.gantt_baseline_late({ count: late, days: mostLate }));
    if (early > 0) words.push(m.gantt_baseline_early({ count: early, days: mostEarly }));
    if (plan.undated > 0) words.push(m.gantt_baseline_undated({ count: plan.undated }));
    if (late + early + plan.undated === 0 && plan.compared > 0) {
      words.push(m.gantt_baseline_same());
    }
    if (plan.forVisit) words.push(m.gantt_baseline_visit());
  }
  return words;
}
