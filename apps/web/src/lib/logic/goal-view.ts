/**
 * What the goals screen draws, computed without the DOM: the order of the alignment
 * tree, the counts of the status pills, the light of a status, a key result's value as
 * text, and the geometry of the progress sparkline (`GoalSparkline.svelte`).
 */
import type {
  CheckinStatus,
  GoalProgressPoint,
  GoalStatus,
  GoalView,
  KeyResultView,
} from './goal-wire.ts';

/** The four lights a check-in gives, in the order the composer offers them. */
export const CHECKIN_STATUSES: readonly CheckinStatus[] = [
  'on_track',
  'at_risk',
  'off_track',
  'achieved',
];

/** The statuses the pills filter by: the four lights (a dropped goal is in none). */
export const STATUS_PILLS: readonly CheckinStatus[] = CHECKIN_STATUSES;

/** The most words a search of the goals asks for: the server refuses more. */
const SEARCH_WORDS_MAX = 8;

/** The words of a search as the list asks for them: trimmed, the first eight. */
export function searchWords(typed: string): string {
  const words = typed.trim().split(/\s+/u);
  return words.slice(0, SEARCH_WORDS_MAX).join(' ');
}

/** The colour family of a status, which the badge and the dots draw. */
export type StatusTone = 'green' | 'yellow' | 'red' | 'blue' | 'gray';

export function toneOf(status: GoalStatus | CheckinStatus): StatusTone {
  switch (status) {
    case 'on_track':
      return 'green';
    case 'at_risk':
      return 'yellow';
    case 'off_track':
      return 'red';
    case 'achieved':
      return 'blue';
    case 'dropped':
      return 'gray';
  }
}

/** A goal as the list draws it: how deep it sits in the alignment tree. */
export interface PlacedGoal {
  readonly view: GoalView;
  readonly depth: 0 | 1;
}

/**
 * `goals` in tree order: each goal of the top level, then the goals aligned under it.
 * A goal whose parent is not in `goals` (filtered out, or archived) stands at the top.
 */
export function alignmentOrder(goals: readonly GoalView[]): PlacedGoal[] {
  const listed = new Set(goals.map((view) => view.goal.id));
  const children = new Map<string, GoalView[]>();
  const roots: GoalView[] = [];
  for (const view of goals) {
    const parent = view.goal.parentGoalId;
    if (parent !== null && listed.has(parent)) {
      const under = children.get(parent);
      if (under) under.push(view);
      else children.set(parent, [view]);
    } else {
      roots.push(view);
    }
  }
  return roots.flatMap((root) => [
    { view: root, depth: 0 as const },
    ...(children.get(root.goal.id) ?? []).map((view) => ({ view, depth: 1 as const })),
  ]);
}

/** How many of `goals` are in each status of the pills. */
export function statusCounts(goals: readonly GoalView[]): Record<CheckinStatus, number> {
  const counts: Record<CheckinStatus, number> = {
    on_track: 0,
    at_risk: 0,
    off_track: 0,
    achieved: 0,
  };
  for (const view of goals) {
    const status = view.goal.status;
    if (status !== 'dropped') counts[status] += 1;
  }
  return counts;
}

/** `value` as a key result writes it: no more than two decimals, none when whole. */
export function formatValue(value: number, locale: string): string {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }).format(value);
}

/** `current / target unit`, as the key result's row writes it. */
export function keyResultFigure(kr: KeyResultView, locale: string): string {
  const unit = kr.unit ? ` ${kr.unit}` : '';
  return `${formatValue(kr.currentValue, locale)} / ${formatValue(kr.targetValue, locale)}${unit}`;
}

/** A whole percentage in `0..=100`: what a bar and a figure show. */
export function wholePercent(percent: number): number {
  if (!Number.isFinite(percent)) return 0;
  return Math.min(100, Math.max(0, Math.round(percent)));
}

/** The most decimal places a slider's step goes down to. */
const STEP_PLACES_MAX = 6;

/** The decimal places `value` is written with, up to {@link STEP_PLACES_MAX}. */
function decimalPlaces(value: number): number {
  for (let places = 0; places < STEP_PLACES_MAX; places += 1) {
    const scaled = value * 10 ** places;
    if (Math.abs(scaled - Math.round(scaled)) <= 1e-9 * Math.max(1, Math.abs(scaled))) {
      return places;
    }
  }
  return STEP_PLACES_MAX;
}

/**
 * The step of a key result's slider: a hundredth up to a span of 1, a tenth up to 10,
 * else 1, and never coarser than the decimal places of its two ends, as a range snaps
 * to `min + n·step` and would otherwise stop short of the far end.
 */
export function sliderStep(start: number, target: number): number {
  const span = Math.abs(target - start);
  if (span === 0 || !Number.isFinite(span)) return 1;
  const places = span <= 1 ? 2 : span <= 10 ? 1 : 0;
  return 10 ** -Math.max(places, decimalPlaces(start), decimalPlaces(target));
}

/** The geometry of a sparkline: its line, its points, and its last point. */
export interface Sparkline {
  readonly path: string;
  readonly points: readonly { x: number; y: number; status: CheckinStatus }[];
}

/**
 * The sparkline of `history` (oldest first) in a box of `width` × `height` with `pad`
 * on every side: x by the order of the check-ins, y by their progress (0 at the bottom,
 * 100 at the top). One point is drawn at the middle; none draws nothing.
 */
export function sparkline(
  history: readonly GoalProgressPoint[],
  width: number,
  height: number,
  pad: number,
): Sparkline {
  const innerWidth = Math.max(0, width - pad * 2);
  const innerHeight = Math.max(0, height - pad * 2);
  const steps = history.length - 1;
  const points = history.map((point, index) => ({
    x: round(pad + (steps > 0 ? (innerWidth * index) / steps : innerWidth / 2)),
    y: round(pad + innerHeight * (1 - wholePercent(point.progressPercent) / 100)),
    status: point.status,
  }));
  const path = points
    .map((point, index) => `${index === 0 ? 'M' : 'L'}${point.x} ${point.y}`)
    .join(' ');
  return { path, points };
}

function round(value: number): number {
  return Math.round(value * 100) / 100;
}

/** The progress of the first and the last of `history`, which the sparkline's text says. */
export function historyEnds(
  history: readonly GoalProgressPoint[],
): { first: number; last: number } | undefined {
  const first = history[0];
  const last = history.at(-1);
  if (!first || !last) return undefined;
  return { first: first.progressPercent, last: last.progressPercent };
}
