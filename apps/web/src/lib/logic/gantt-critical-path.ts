/**
 * The critical path of a chart: of the cards joined by dependencies, those
 * that cannot take a day longer, or start a day later, without the end of
 * their chain moving.
 *
 * - Only cards a dependency joins are in it. A card on its own is on no path:
 *   counted in, one card far ahead would be "critical" and nothing else.
 * - A card nothing comes before starts on the day it is placed on; every card
 *   after it as early as what it comes after lets it. The days people leave
 *   between two bars (a weekend, a holiday) are theirs and hold nothing up, so
 *   they are no slack: it is told of the tightest plan the dependencies allow,
 *   not of the gaps on the chart.
 * - What a dependency asks is what `isDependencyViolated` asks, for all four
 *   kinds and the lag: with no lag a card may start on the day the one before
 *   it ends, as the marks of "out of order" and Auto-shift have it.
 * - Each group of cards that dependencies join has an end of its own, and so a
 *   path of its own: two plans on one board do not hide each other.
 * - Cards on a loop have no order. They are told apart (`cycleIds`) and the
 *   rest is worked out without them.
 *
 * Days are whole numbers here, counted from the first day of any bar: a lead of
 * ten years on the year 1 is a day no date can be written for. Each card and
 * each dependency is looked at a fixed number of times.
 */
import { daysBetween } from './dates.ts';
import { edgesOnLoops, type Days, type RelationEdge } from './dependencies.ts';
import { edgeKey } from './gantt-arrows.ts';

/** A card with a bar. */
export interface PlannedBar extends Days {
  id: string;
}

/** The days a card may be on, counted from the first day of the chart's bars. */
export interface CardFloat {
  earliestStart: number;
  earliestFinish: number;
  latestStart: number;
  latestFinish: number;
  /** How many days the card may slip before the end of its chain does; never below nothing. */
  slack: number;
}

export interface CriticalPath {
  /** For each card a dependency joins and no loop holds. */
  floats: ReadonlyMap<string, CardFloat>;
  /** The cards without slack. */
  criticalIds: ReadonlySet<string>;
  /** By `edgeKey`: the dependencies that hold a critical card where it is. */
  criticalEdges: ReadonlySet<string>;
  /** The critical cards again, those of each group of joined cards apart. */
  paths: readonly (readonly string[])[];
  /** The cards on a loop, left out. */
  cycleIds: ReadonlySet<string>;
}

/** A dependency as what it asks of two starts: `to` starts at least `gap` days after `from`. */
interface Link {
  key: string;
  from: string;
  to: string;
  gap: number;
}

interface Network {
  /** How many days after its start each card ends. */
  lengths: Map<string, number>;
  /** The links out of and into each card. */
  after: Map<string, Link[]>;
  before: Map<string, Link[]>;
}

function networkOf(bars: ReadonlyMap<string, PlannedBar>, edges: readonly RelationEdge[]): Network {
  const network: Network = { lengths: new Map(), after: new Map(), before: new Map() };
  const lengthOf = (id: string): number => {
    const known = network.lengths.get(id);
    if (known !== undefined) return known;
    const bar = bars.get(id);
    const length = bar ? Math.max(0, daysBetween(bar.first, bar.last)) : 0;
    network.lengths.set(id, length);
    network.after.set(id, []);
    network.before.set(id, []);
    return length;
  };
  for (const edge of edges) {
    const [from, to] = [lengthOf(edge.from), lengthOf(edge.to)];
    const anchor = edge.kind === 'fs' || edge.kind === 'ff' ? from : 0;
    const target = edge.kind === 'fs' || edge.kind === 'ss' ? 0 : to;
    const link = {
      key: edgeKey(edge),
      from: edge.from,
      to: edge.to,
      gap: anchor + edge.lagDays - target,
    };
    network.after.get(edge.from)?.push(link);
    network.before.get(edge.to)?.push(link);
  }
  return network;
}

/** The cards, each after every card it comes after. There is no loop among them. */
function inOrder({ after, before }: Network): string[] {
  const waiting = new Map([...before].map(([id, links]) => [id, links.length]));
  const order = [...waiting].flatMap(([id, count]) => (count === 0 ? [id] : []));
  // Grows as it is walked: a card joins once the last card before it was passed.
  for (const id of order) {
    for (const { to } of after.get(id) ?? []) {
      const left = (waiting.get(to) ?? 0) - 1;
      waiting.set(to, left);
      if (left === 0) order.push(to);
    }
  }
  return order;
}

/** The cards apart by group: those that dependencies join, one way or the other. */
function groupsOf({ after, before }: Network): string[][] {
  const seen = new Set<string>();
  const groups: string[][] = [];
  for (const root of after.keys()) {
    if (seen.has(root)) continue;
    seen.add(root);
    const group = [root];
    // Grows as it is walked, as `inOrder` does.
    for (const id of group) {
      const beside = [
        ...(after.get(id) ?? []).map((link) => link.to),
        ...(before.get(id) ?? []).map((link) => link.from),
      ];
      for (const other of beside) {
        if (seen.has(other)) continue;
        seen.add(other);
        group.push(other);
      }
    }
    groups.push(group);
  }
  return groups;
}

/**
 * The critical path of `bars` by the dependencies between them. A dependency on
 * a card without a bar asks nothing. `looping` are cards known to be on a loop
 * that these bars do not show whole (one of its cards has no date, say).
 */
export function criticalPathOf(
  bars: Iterable<PlannedBar>,
  edges: readonly RelationEdge[],
  looping: ReadonlySet<string> = new Set(),
): CriticalPath {
  const placed = new Map([...bars].map((bar) => [bar.id, bar]));
  const between = edges.filter(({ from, to }) => placed.has(from) && placed.has(to));
  const cycleIds = new Set(edgesOnLoops(between).flatMap(({ from, to }) => [from, to]));
  for (const id of looping) if (placed.has(id)) cycleIds.add(id);

  const network = networkOf(
    placed,
    between.filter(({ from, to }) => !cycleIds.has(from) && !cycleIds.has(to)),
  );
  const order = inOrder(network);
  const lengthOf = (id: string): number => network.lengths.get(id) ?? 0;
  const daysOf = (id: string): Days | undefined => placed.get(id);
  const origin = reachOf(order, daysOf)?.first;

  const earliest = new Map<string, number>();
  for (const id of order) {
    const links = network.before.get(id) ?? [];
    const first = daysOf(id)?.first;
    const own = origin && first ? daysBetween(origin, first) : 0;
    const bounds = links.map((link) => (earliest.get(link.from) ?? 0) + link.gap);
    earliest.set(id, links.length === 0 ? own : bounds.reduce((a, b) => Math.max(a, b)));
  }

  const groups = groupsOf(network);
  const ends = new Map<string, number>();
  for (const group of groups) {
    const end = group.reduce(
      (last, id) => Math.max(last, (earliest.get(id) ?? 0) + lengthOf(id)),
      -Infinity,
    );
    for (const id of group) ends.set(id, end);
  }
  const latest = new Map<string, number>();
  for (const id of order.toReversed()) {
    const links = network.after.get(id) ?? [];
    const own = (ends.get(id) ?? 0) - lengthOf(id);
    latest.set(
      id,
      links.reduce((least, link) => Math.min(least, (latest.get(link.to) ?? 0) - link.gap), own),
    );
  }
  const found = told(network, order, earliest, latest);
  const paths = groups.map((group) => group.filter((id) => found.criticalIds.has(id)));
  return { cycleIds, paths, ...found };
}

/** What the earliest and the latest starts say of each card and of each dependency. */
function told(
  network: Network,
  order: readonly string[],
  earliest: ReadonlyMap<string, number>,
  latest: ReadonlyMap<string, number>,
): Omit<CriticalPath, 'cycleIds' | 'paths'> {
  const floats = new Map<string, CardFloat>();
  const criticalIds = new Set<string>();
  const criticalEdges = new Set<string>();
  for (const id of order) {
    const [earliestStart, latestStart] = [earliest.get(id) ?? 0, latest.get(id) ?? 0];
    const length = network.lengths.get(id) ?? 0;
    const slack = latestStart - earliestStart;
    floats.set(id, {
      earliestStart,
      earliestFinish: earliestStart + length,
      latestStart,
      latestFinish: latestStart + length,
      slack,
    });
    if (slack > 0) continue;
    criticalIds.add(id);
    // Two critical cards may also be joined by a dependency that leaves room: it holds nothing.
    for (const link of network.before.get(id) ?? []) {
      const start = earliest.get(link.from) ?? 0;
      if (criticalIds.has(link.from) && start + link.gap === earliestStart) {
        criticalEdges.add(link.key);
      }
    }
  }
  return { floats, criticalIds, criticalEdges };
}

/** The days the bars of `cardIds` reach over as drawn; none where none has a bar. */
function reachOf(
  cardIds: Iterable<string>,
  daysOf: (cardId: string) => Days | undefined,
): Days | undefined {
  let reach: Days | undefined;
  for (const id of cardIds) {
    const days = daysOf(id);
    if (!days) continue;
    const { first, last } = reach ?? days;
    reach = {
      first: days.first < first ? days.first : first,
      last: days.last > last ? days.last : last,
    };
  }
  return reach;
}

/**
 * How many days the longest of `paths` reaches over as drawn, both ends
 * included: two plans months apart are not one long one.
 */
export function longestPath(
  paths: CriticalPath['paths'],
  daysOf: (cardId: string) => Days | undefined,
): number {
  let most = 0;
  for (const path of paths) {
    const reach = reachOf(path, daysOf);
    if (reach) most = Math.max(most, daysBetween(reach.first, reach.last) + 1);
  }
  return most;
}
