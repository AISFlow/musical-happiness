/**
 * What the insights dialog shows, and what the reader chose of it: which
 * cards are counted (all of the board's, or the ones the view shows), the
 * property they are counted by, the chart, the person, status, date and
 * number properties, what the cards' age is counted from, and the part whose
 * cards are listed.
 *
 * A choice names a property by its identifier; a property that is gone, or
 * none chosen, gives way to the default, so that a board changed while the
 * dialog is open never leaves it pointing at nothing. The part whose cards
 * are listed is looked up again in what is counted now: the list follows
 * the cards as they change, and closes when its part is gone (one status of
 * a person's bar too, rather than widening to the whole bar).
 */
import { completionDateOf } from '$lib/logic/board-insights-completion.ts';
import { statusPropertyOf } from '$lib/logic/card-hierarchy.ts';
import { DONE_FILTER_ID } from '$lib/logic/filter-done.ts';
import type { FilterClause, PropertyTemplate } from '$lib/logic/wire.ts';

import { agingOf, type AgeMeasure, type AgeSpread } from './insights-aging.ts';
import { bandLabel, measureLabel, staleLabel } from './insights-aging-texts.ts';
import { assigneeLoadOf, attentionOf, throughputOf, type LoadRow } from './insights-attention.ts';
import {
  FOLDED_KEY,
  foldParts,
  heldBy,
  SERIES_COLORS,
  type BarInput,
  type DonutPart,
  type LegendItem,
} from './insights-chart.ts';
import { clause } from './insights-filter.ts';
import {
  completionOf,
  defaultGrouping,
  distributionOf,
  doneByRuleOf,
  duePropertyOf,
  horizonFor,
  isGroupable,
  isPeople,
  kpisOf,
  workloadOf,
  workloadStatuses,
  type Bucket,
  type Horizon,
  type InsightsBoard,
  type InsightsCard,
  type InsightsClock,
  type InsightsNames,
} from './insights-math.ts';
import { cardStats, statsByBucket } from './insights-stats.ts';
import { horizonLabel, loadLabel } from './insights-texts.ts';

export type Scope = 'all' | 'view';
export type ChartKind = 'bar' | 'donut';
export type SectionId = 'distribution' | 'workload' | 'deadlines' | 'load' | 'aging';

/** What the insights are counted from. */
export interface InsightsSource {
  board: InsightsBoard;
  allCards: readonly InsightsCard[];
  viewCards: readonly InsightsCard[];
  viewGroupBy: string | undefined;
  clock: InsightsClock;
  names: InsightsNames;
  /** Every card of the board: a card whose parent is one of them is a sub-card. */
  parents: ReadonlySet<string>;
  /** The name of the part a donut folds the smallest into. */
  other: string;
}

/** The part whose cards are listed: a row, or one part (`part`) of a stacked row. */
export interface Selection {
  section: SectionId;
  key: string;
  part?: string | undefined;
  /** Pressed on the donut: `key` is then a donut part's (`DonutPart`), not a bucket's. */
  donut?: boolean | undefined;
}

/** The cards of the part listed, and the conditions that narrow a view to them, where there are. */
export interface Drill {
  selection: Selection;
  label: string;
  cardIds: string[];
  filters: FilterClause[];
}

/** A bar of one part per bucket. */
const bucketBars = (buckets: readonly Bucket[]): BarInput[] =>
  buckets.map((bucket) => ({
    key: bucket.key,
    label: bucket.label,
    parts: [
      { key: bucket.key, label: bucket.label, count: bucket.cardIds.length, color: bucket.color },
    ],
  }));

/** The bars of the deadlines, named. */
const horizonBars = (horizon: Horizon): BarInput[] =>
  bucketBars(horizon.buckets.map((bucket) => ({ ...bucket, label: horizonLabel(bucket.key) })));

/** The bars of the bands of the cards' age. */
const ageBars = ({ bands }: AgeSpread): BarInput[] =>
  bucketBars(bands.map((band) => ({ ...band, key: band.id, label: bandLabel(band.id) })));

/** The part of a group's row of the aging that lists its stale cards; a band has no part. */
export const STALE_PART = 'stale';

/** The parts of a person's bar: their open cards, then those done. */
const LOAD_PARTS = [
  { key: 'open', color: 'option-blue' },
  { key: 'done', color: 'option-green' },
] as const;

/** A person's bar, its open and done cards stacked. */
const loadBar = (row: LoadRow): BarInput => ({
  key: row.key,
  label: row.label,
  parts: LOAD_PARTS.map(({ key, color }) => ({
    key,
    label: loadLabel(key),
    count: row[key].length,
    color,
  })),
});

const byId = <T extends { id: string }>(list: readonly T[], id: string | undefined) =>
  id === undefined ? undefined : list.find((item) => item.id === id);

/** The parts of a donut: the largest seven and "Other"; people in distinct colours. */
function donutParts(buckets: readonly Bucket[], people: boolean, other: string): DonutPart[] {
  const parts = buckets.map((bucket, at) => ({
    key: bucket.key,
    label: bucket.label,
    count: bucket.cardIds.length,
    color: people && bucket.key !== '' ? (SERIES_COLORS[at] ?? 'input-border') : bucket.color,
  }));
  return foldParts(parts, SERIES_COLORS.length, other);
}

export class InsightsState {
  scope = $state<Scope>('view');
  chart = $state<ChartKind>('bar');
  groupId = $state<string | undefined>(undefined);
  personId = $state<string | undefined>(undefined);
  /** The status the workload is split by; '' for none. */
  statusId = $state<string | undefined>(undefined);
  dateId = $state<string | undefined>(undefined);
  numberId = $state<string | undefined>(undefined);
  /** What the age of the cards is counted from. */
  ageBy = $state<AgeMeasure>('edited');
  selection = $state.raw<Selection | undefined>(undefined);

  readonly #source: () => InsightsSource;

  constructor(source: () => InsightsSource) {
    this.#source = source;
  }

  readonly source = $derived.by(() => this.#source());
  readonly properties = $derived(this.source.board.properties);
  readonly cards = $derived(this.scope === 'all' ? this.source.allCards : this.source.viewCards);
  readonly kpis = $derived(
    kpisOf(this.cards, this.source.board, this.source.clock, this.source.parents),
  );

  readonly groupable = $derived(this.properties.filter(isGroupable));
  readonly grouping = $derived(
    byId(this.groupable, this.groupId) ?? defaultGrouping(this.properties, this.source.viewGroupBy),
  );
  readonly distribution = $derived(
    this.grouping && distributionOf(this.cards, this.grouping, this.source.names),
  );
  /** A donut is drawn only of parts that make a whole. */
  readonly donut = $derived(this.chart === 'donut' && this.distribution?.multi === false);
  readonly donutParts = $derived<DonutPart[]>(
    this.distribution
      ? donutParts(
          this.distribution.buckets,
          isPeople(this.distribution.property),
          this.source.other,
        )
      : [],
  );

  readonly people = $derived(this.properties.filter(isPeople));
  readonly person = $derived(byId(this.people, this.personId) ?? this.people[0]);
  readonly statuses = $derived(this.properties.filter((property) => property.type === 'select'));
  /** The board's status, where it is one of options and no checkbox. */
  readonly boardStatus = $derived.by((): PropertyTemplate | undefined => {
    const board = statusPropertyOf(this.properties);
    return board?.type === 'select' ? board : undefined;
  });
  readonly status = $derived.by((): PropertyTemplate | undefined => {
    if (this.statusId === '') return undefined;
    return byId(this.statuses, this.statusId) ?? this.boardStatus ?? this.statuses[0];
  });
  readonly workload = $derived(
    this.person && workloadOf(this.cards, this.person, this.status, this.source.names),
  );

  readonly workloadBars = $derived<BarInput[]>(
    this.workload?.rows.map((row) => ({
      key: row.key,
      label: row.label,
      parts: row.segments.map((segment) => ({
        key: segment.key,
        label: segment.label,
        count: segment.cardIds.length,
        color: segment.color,
      })),
    })) ?? [],
  );
  /** The statuses the workload's bars are split into, in the status property's order. */
  readonly workloadLegend = $derived<LegendItem[]>(
    this.workload ? workloadStatuses(this.workload) : [],
  );

  readonly dates = $derived(this.properties.filter((property) => property.type === 'date'));
  readonly date = $derived(byId(this.dates, this.dateId) ?? duePropertyOf(this.source.board));
  readonly horizon = $derived(
    this.date &&
      horizonFor(this.cards, this.date, doneByRuleOf(this.source.board), this.source.clock),
  );

  /** Whether a card is done, by the board's rule or its status; none where it has neither. */
  readonly done = $derived(completionOf(this.source.board));
  /** The open cards that ask for attention, by the date and the person property chosen. */
  readonly attention = $derived(
    attentionOf(
      this.cards,
      { due: this.date, person: this.person, done: this.done },
      this.source.names,
      this.source.clock,
    ),
  );
  readonly load = $derived(
    this.person &&
      this.done &&
      assigneeLoadOf(this.cards, this.person, this.done, this.source.names),
  );
  readonly loadBars = $derived(this.load?.rows.map(loadBar) ?? []);
  readonly loadLegend = $derived<LegendItem[]>(
    LOAD_PARTS.map(({ key, color }) => ({ key, label: loadLabel(key), color })),
  );
  readonly throughput = $derived(
    this.done &&
      throughputOf(
        this.cards,
        this.done,
        completionDateOf(this.properties, this.source.board.dueDatePropertyId),
        this.source.clock,
      ),
  );

  /** How long the open cards have waited, and which part of the distribution the longest. */
  readonly aging = $derived(
    agingOf(this.cards, {
      nowMs: this.source.clock.nowMs,
      done: this.done,
      distribution: this.distribution,
    }),
  );
  readonly ageBars = $derived(this.aging ? ageBars(this.aging[this.ageBy]) : []);

  readonly horizonBars = $derived(this.horizon ? horizonBars(this.horizon) : []);
  readonly distributionBars = $derived(
    this.distribution ? bucketBars(this.distribution.buckets) : [],
  );

  /** The numbers stored on cards, and those the server computes (formulas and rollups). */
  readonly numberProperties = $derived(
    this.properties.filter(
      ({ type }) => type === 'number' || type === 'formula' || type === 'rollup',
    ),
  );
  readonly number = $derived(
    byId(this.numberProperties, this.numberId) ?? this.numberProperties[0],
  );
  readonly numbers = $derived(
    this.number && {
      name: this.number.name,
      overall: cardStats(this.cards, this.number.id),
      lines: this.distribution
        ? statsByBucket(this.cards, this.number.id, this.distribution.buckets)
        : [],
    },
  );

  /** The part listed, as it is counted now; none where it is gone. */
  readonly drill = $derived.by((): Drill | undefined => {
    const selection = this.selection;
    if (!selection) return undefined;
    if (selection.section === 'distribution') return this.#distributionDrill(selection);
    if (selection.section === 'workload') return this.#workloadDrill(selection);
    if (selection.section === 'load') return this.#loadDrill(selection);
    if (selection.section === 'aging') return this.#agingDrill(selection);
    const bucket = this.horizon?.buckets.find((one) => one.key === selection.key);
    return (
      bucket && { selection, label: horizonLabel(bucket.key), cardIds: bucket.cardIds, filters: [] }
    );
  });

  #distributionDrill(selection: Selection): Drill | undefined {
    const buckets = this.distribution?.buckets ?? [];
    // A key of the donut's is never looked up among the bars', nor one of the bars' there.
    if (Boolean(selection.donut) !== this.donut) return undefined;
    if (!selection.donut) {
      const bucket = buckets.find((one) => one.key === selection.key);
      if (!bucket) return undefined;
      const filters = bucket.filter ? [bucket.filter] : [];
      return { selection, label: bucket.label, cardIds: bucket.cardIds, filters };
    }
    const part = this.donutParts.find((one) => one.key === selection.key);
    if (!part) return undefined;
    const parts = heldBy(part, buckets);
    // A donut is drawn of parts that make a whole: no card is in two of them.
    const cardIds = parts.flatMap((one) => one.cardIds);
    const kept = part.key === FOLDED_KEY ? undefined : parts[0]?.filter;
    return { selection, label: part.label, cardIds, filters: kept ? [kept] : [] };
  }

  #workloadDrill(selection: Selection): Drill | undefined {
    const row = this.workload?.rows.find((one) => one.key === selection.key);
    if (!row) return undefined;
    const rowFilters = row.filter ? [row.filter] : [];
    if (selection.part === undefined) {
      return { selection, label: row.label, cardIds: row.cardIds, filters: rowFilters };
    }
    const part = row.segments.find((one) => one.key === selection.part);
    if (!part) return undefined;
    return {
      selection,
      label: `${row.label} · ${part.label}`,
      cardIds: part.cardIds,
      // Where either part has no filter that matches its cards exactly, the view is not narrowed.
      filters: row.filter && part.filter ? [row.filter, part.filter] : [],
    };
  }

  /** A person's cards, or the open or the done ones alone, which a filter says by the board's rule. */
  #loadDrill(selection: Selection): Drill | undefined {
    const row = this.load?.rows.find((one) => one.key === selection.key);
    if (!row) return undefined;
    const part = LOAD_PARTS.find((one) => one.key === selection.part)?.key;
    if (part === undefined) {
      const filters = row.filter ? [row.filter] : [];
      return { selection, label: row.label, cardIds: [...row.open, ...row.done], filters };
    }
    const done = clause(DONE_FILTER_ID, part === 'done' ? 'isSet' : 'isNotSet', []);
    return {
      selection,
      label: `${row.label} · ${loadLabel(part)}`,
      cardIds: row[part],
      filters: row.filter && doneByRuleOf(this.source.board) ? [row.filter, done] : [],
    };
  }

  /** The cards of a band, or the stale ones of a group: no filter of a view says how old a card is. */
  #agingDrill(selection: Selection): Drill | undefined {
    const { aging, ageBy } = this;
    if (selection.part === STALE_PART) {
      const group = aging?.groups.find((one) => one.key === selection.key);
      if (!group || group.stale.length === 0) return undefined;
      const label = `${group.label} · ${staleLabel()}`;
      return { selection, label, cardIds: group.stale, filters: [] };
    }
    const band = aging?.[ageBy].bands.find((one) => one.id === selection.key);
    if (!band) return undefined;
    const label = `${measureLabel(ageBy)} · ${bandLabel(band.id)}`;
    return { selection, label, cardIds: band.cardIds, filters: [] };
  }

  /**
   * Counts the age of the cards from their last edit or their making. A band listed is of the
   * other, and is put away; the stale cards of a group are the same by either.
   */
  countAgeFrom(measure: AgeMeasure): void {
    if (this.ageBy === measure) return;
    this.ageBy = measure;
    const open = this.selection;
    if (open?.section === 'aging' && open.part !== STALE_PART) this.selection = undefined;
  }

  /** Lists the cards of a part; the part listed already, pressed again, closes its list. */
  choose(section: SectionId, key: string, part?: string): void {
    const now = this.selection;
    const donut = section === 'distribution' && this.donut;
    const same =
      now?.section === section &&
      now.key === key &&
      now.part === part &&
      Boolean(now.donut) === donut;
    this.selection = same ? undefined : { section, key, part, donut };
  }
}
