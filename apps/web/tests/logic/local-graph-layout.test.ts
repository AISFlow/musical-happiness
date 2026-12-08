/**
 * Where a local graph's nodes are drawn (features/graph/local-layout.ts): the
 * focus in the middle, one link away on the inner ring, two on the outer;
 * the same graph, the same picture.
 */
import { describe, expect, it } from 'vitest';

import { cutLabel, distancesFrom, layoutLocal } from '$lib/features/graph/local-layout.ts';
import type { GraphEdge, GraphNode } from '$lib/state/graph-types.ts';

const node = (id: string): GraphNode => ({
  id,
  kind: 'page',
  title: id,
  containerId: 'w',
  containerTitle: 'Wiki',
  containerKind: 'wiki',
  degree: 0,
});
const edge = (sourceId: string, targetId: string): GraphEdge => ({
  sourceId,
  targetId,
  kind: 'body_link',
});

describe('the layout of a local graph', () => {
  const nodes = ['f', 'a', 'b', 'c'].map(node);
  const edges = [edge('f', 'a'), edge('b', 'f'), edge('a', 'c')];

  it('counts links either way', () => {
    const distance = distancesFrom(edges, 'f');
    expect(Object.fromEntries(distance)).toEqual({ f: 0, a: 1, b: 1, c: 2 });
  });

  it('puts the focus in the middle and each ring further out', () => {
    const placed = layoutLocal(nodes, edges, 'f', 100);
    const far = (id: string): number => {
      const at = placed.get(id);
      return at ? Math.round(Math.hypot(at.x, at.y)) : -1;
    };
    expect(far('f')).toBe(0);
    expect(far('a')).toBe(far('b'));
    expect(far('c')).toBeGreaterThan(far('a'));
    expect(layoutLocal(nodes, edges, 'f', 100)).toEqual(placed);
  });

  it('cuts a long title at whole letters', () => {
    expect(cutLabel('짧은 제목', 12)).toBe('짧은 제목');
    expect(cutLabel('아주아주아주아주아주아주긴제목', 5)).toBe('아주아주…');
  });
});
