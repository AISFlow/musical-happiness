/**
 * The critical path of a Gantt chart (lib/logic/gantt-critical-path.ts): slack for
 * each kind of dependency, a path for each group, and what a loop leaves out.
 */
import fc from 'fast-check';
import { describe, expect, it } from 'vitest';

import { addDays, calendarDate } from '$lib/logic/dates.ts';
import type { RelationEdge } from '$lib/logic/dependencies.ts';
import { edgeKey } from '$lib/logic/gantt-arrows.ts';
import { criticalPathOf, longestPath, type PlannedBar } from '$lib/logic/gantt-critical-path.ts';

type RelationKind = RelationEdge['kind'];
const DAY = calendarDate(2026, 12, 1);
/** A card that starts `at` days into the plan and takes `length` days. */
const bar = (id: string, at: number, length = 1): PlannedBar => ({
  id,
  first: addDays(DAY, at),
  last: addDays(DAY, at + length - 1),
});
const link = (from: string, to: string, kind: RelationKind = 'fs', lagDays = 0): RelationEdge => ({
  from,
  to,
  kind,
  lagDays,
});
/** What is found, short: the slack of each card, the critical links as `a>b`, the cards on a loop. */
function solved(bars: PlannedBar[], edges: RelationEdge[], looping?: ReadonlySet<string>) {
  const { floats, criticalIds, criticalEdges, cycleIds } = criticalPathOf(bars, edges, looping);
  const slack = Object.fromEntries([...floats].map(([id, float]) => [id, float.slack]));
  expect([...criticalIds].sort()).toEqual(
    Object.keys(slack)
      .filter((id) => slack[id] === 0)
      .sort(),
  );
  const links = edges.filter((edge) => criticalEdges.has(edgeKey(edge)));
  return {
    slack,
    links: links.map(({ from, to }) => `${from}>${to}`),
    loops: [...cycleIds].sort(),
  };
}

describe('the critical path', () => {
  // a: 3 days, then b: 7; then c: 14 beside d: 7; e: 9 after c; f: 1 after e and d. Gaps between them.
  const PLAN = [
    bar('a', 0, 3),
    bar('b', 3, 7),
    bar('c', 10, 14),
    bar('d', 11, 7),
    bar('e', 27, 9),
    bar('f', 37),
  ];
  const LINKS = [
    ['a', 'b'],
    ['b', 'c'],
    ['b', 'd'],
    ['c', 'e'],
    ['e', 'f'],
    ['d', 'f'],
  ];

  it('is the chain that holds the end, whatever days were left between its bars', () => {
    const edges = LINKS.map(([from = '', to = '']) => link(from, to));
    const { slack, links, loops } = solved(PLAN, edges);
    expect(slack).toEqual({ a: 0, b: 0, c: 0, d: 15, e: 0, f: 0 });
    expect(links).toEqual(['a>b', 'b>c', 'c>e', 'e>f']);
    expect(loops).toEqual([]);
    const float = criticalPathOf(PLAN, edges).floats.get('d');
    expect(float).toMatchObject({ earliestStart: 8, earliestFinish: 14, latestStart: 23 });
  });

  // `a` takes 5 days, `b` takes 3 and `long` 20, both after `a`: the slack of `b` tells its earliest start.
  it.each<[RelationKind, number, number]>([
    ['fs', 0, 4],
    ['fs', 2, 6],
    ['fs', -1, 3],
    ['ss', 0, 0],
    ['ss', 3, 3],
    ['ff', 0, 2],
    ['ff', 4, 6],
    ['sf', 0, -2],
    ['sf', 6, 4],
  ])('reads %s with a lag of %i days: the next card starts on day %i', (kind, lag, start) => {
    const bars = [bar('a', 0, 5), bar('b', 9, 3), bar('long', 9, 20)];
    const { floats } = criticalPathOf(bars, [link('a', 'b', kind, lag), link('a', 'long')]);
    expect(floats.get('b')?.earliestStart).toBe(start);
    expect(floats.get('b')?.slack).toBe(4 + 19 - (start + 2));
  });

  it.each<[string, PlannedBar[], RelationEdge[], ReturnType<typeof solved>]>([
    ['nothing is linked', [bar('a', 0), bar('b', 90)], [], { slack: {}, links: [], loops: [] }],
    [
      'a card far ahead is on its own',
      [bar('a', 0), bar('b', 1), bar('alone', 400)],
      [link('a', 'b')],
      { slack: { a: 0, b: 0 }, links: ['a>b'], loops: [] },
    ],
    [
      'two plans share a board',
      [bar('a', 0), bar('b', 1), bar('x', 200, 9), bar('y', 210)],
      [link('a', 'b'), link('x', 'y')],
      { slack: { a: 0, b: 0, x: 0, y: 0 }, links: ['a>b', 'x>y'], loops: [] },
    ],
    [
      'a link between critical cards leaves room',
      [bar('a', 0, 3), bar('b', 3, 3), bar('c', 6)],
      [link('a', 'b'), link('b', 'c'), link('a', 'c')],
      { slack: { a: 0, b: 0, c: 0 }, links: ['a>b', 'b>c'], loops: [] },
    ],
    [
      'a loop hangs on a chain',
      [bar('a', 0), bar('b', 1), bar('x', 2), bar('y', 3)],
      [link('a', 'b'), link('b', 'x'), link('x', 'y'), link('y', 'x', 'ss')],
      { slack: { a: 0, b: 0 }, links: ['a>b'], loops: ['x', 'y'] },
    ],
    [
      'a card comes after itself, or after one without a bar',
      [bar('a', 0), bar('b', 1)],
      [link('a', 'a'), link('gone', 'b')],
      { slack: {}, links: [], loops: ['a'] },
    ],
  ])('where %s', (_, bars, edges, expected) => {
    expect(solved(bars, edges)).toEqual(expected);
  });

  it('keeps the paths of two plans apart, and is as long as the longer of them', () => {
    const bars = [bar('a', 0), bar('b', 1), bar('short', 1), bar('x', 200, 9), bar('y', 210)];
    const edges = [link('a', 'b', 'fs', 5), link('a', 'short'), link('x', 'y')];
    const { paths } = criticalPathOf(bars, edges);
    expect(paths).toEqual([
      ['a', 'b'],
      ['x', 'y'],
    ]);
    // The second is the longer: 9 days, one between and one more, not the 211 from first to last.
    const daysOf = (id: string) => bars.find((each) => each.id === id);
    expect([longestPath(paths, daysOf), longestPath([], daysOf)]).toEqual([11, 0]);
  });

  it('looks at each card and link once: 20,000 cards, with more ways through than can be walked', () => {
    // A ladder: from either card of a rung to both of the next.
    const rungs = 10_000;
    const bars = Array.from({ length: rungs }, (_, at) => [
      bar(`l${at}`, at),
      bar(`r${at}`, at, 2),
    ]);
    const edges = bars
      .slice(1)
      .flatMap((_, at) =>
        ['l', 'r'].flatMap((from) =>
          ['l', 'r'].map((to) => link(`${from}${at}`, `${to}${at + 1}`)),
        ),
      );
    const { criticalIds, floats } = criticalPathOf(bars.flat(), edges);
    expect([criticalIds.size, floats.get('l0')?.slack]).toEqual([rungs, 1]);
  });

  it('leaves out the cards known to be on a loop its bars do not show', () => {
    const edges = [link('a', 'b'), link('b', 'c')];
    const bars = [bar('a', 0), bar('b', 1), bar('c', 2)];
    expect(solved(bars, edges, new Set(['c', 'undated']))).toEqual({
      slack: { a: 0, b: 0 },
      links: ['a>b'],
      loops: ['c'],
    });
  });

  it('gives each card the days it can slip before the end of a plan does, loops or none', () => {
    const KINDS: RelationKind[] = ['fs', 'ss', 'ff', 'sf'];
    const ids = ['a', 'b', 'c', 'd', 'e', 'f'];
    const spans = fc.tuple(...ids.map(() => fc.tuple(fc.nat(30), fc.integer({ min: 1, max: 9 }))));
    const some = fc.constantFrom(...ids);
    const edge = fc.tuple(some, some, fc.constantFrom(...KINDS), fc.integer({ min: -4, max: 4 }));
    const once = {
      maxLength: 9,
      selector: ([from, to]: [string, string, RelationKind, number]) => from + to,
    };
    fc.assert(
      fc.property(spans, fc.uniqueArray(edge, once), (placed, drawn) => {
        const bars = placed.map(([at, length], index) => bar(ids[index] ?? '', at, length));
        const edges = drawn.map(([from, to, kind, lag]) => link(from, to, kind, lag));
        const { floats, cycleIds } = criticalPathOf(bars, edges);
        const left = edges.filter(({ from, to }) => !cycleIds.has(from) && !cycleIds.has(to));
        const length = new Map(placed.map(([, days], index) => [ids[index] ?? '', days - 1]));
        /** The last day of each card when `late` starts `by` days late: the links asked until they rest. */
        const finishes = (late = '', by = 0): Map<string, number> => {
          const start = new Map([...floats].map(([id, float]) => [id, float.earliestStart]));
          start.set(late, (start.get(late) ?? 0) + by);
          for (const _ of ids) {
            for (const { from, to, kind, lagDays } of left) {
              const before =
                (start.get(from) ?? 0) + (kind.startsWith('f') ? (length.get(from) ?? 0) : 0);
              const own = kind.endsWith('f') ? (length.get(to) ?? 0) : 0;
              start.set(to, Math.max(start.get(to) ?? 0, before + lagDays - own));
            }
          }
          return new Map(
            [...floats.keys()].map((id) => [id, (start.get(id) ?? 0) + (length.get(id) ?? 0)]),
          );
        };
        /** The cards a chain of links joins to `id`: they share an end. */
        const group = (id: string): Set<string> => {
          const found = new Set([id]);
          for (const _ of ids) {
            for (const { from, to } of left)
              if (found.has(from) || found.has(to)) found.add(from).add(to);
          }
          return found;
        };
        for (const [id, { slack }] of floats) {
          const end = (all: Map<string, number>) =>
            Math.max(...[...group(id)].map((each) => all.get(each) ?? 0));
          const planned = end(finishes());
          expect(slack).toBeGreaterThanOrEqual(0);
          expect(end(finishes(id, slack))).toBe(planned);
          expect(end(finishes(id, slack + 1))).toBe(planned + 1);
        }
      }),
    );
  });
});
