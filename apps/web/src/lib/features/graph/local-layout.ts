/**
 * Where the nodes of a local graph are drawn (LocalGraphPanel.svelte): the
 * block it is around in the middle, what is one link away from it on a ring
 * around it, and what is two away on a wider ring, each beside the first of
 * the ring inside it that it is linked to. The same graph, the same picture:
 * each ring keeps the order of the graph (the most linked first).
 */
import type { Point } from '$lib/logic/viewport.ts';
import type { GraphEdge, GraphNode } from '$lib/state/graph-types.ts';

/** The rings' radii, as parts of half the smaller side of the picture. */
const RING = [0, 0.55, 0.9] as const;

/** How many links away from `focusId` each node is, by the edges either way; none for one not reached. */
export function distancesFrom(edges: readonly GraphEdge[], focusId: string): Map<string, number> {
  const near = new Map<string, Set<string>>();
  const join = (a: string, b: string): void => {
    let set = near.get(a);
    if (!set) {
      set = new Set();
      near.set(a, set);
    }
    set.add(b);
  };
  for (const edge of edges) {
    join(edge.sourceId, edge.targetId);
    join(edge.targetId, edge.sourceId);
  }
  const distance = new Map([[focusId, 0]]);
  let frontier = [focusId];
  for (let hop = 1; frontier.length > 0; hop += 1) {
    const next: string[] = [];
    for (const id of frontier) {
      for (const other of near.get(id) ?? []) {
        if (distance.has(other)) continue;
        distance.set(other, hop);
        next.push(other);
      }
    }
    frontier = next;
  }
  return distance;
}

/**
 * Where each node is drawn, around `(0, 0)`, in a picture `radius` from its
 * middle to its nearest side. A node no edge reaches (one the server took for
 * a link the limit left out) goes on the outer ring.
 */
export function layoutLocal(
  nodes: readonly GraphNode[],
  edges: readonly GraphEdge[],
  focusId: string,
  radius: number,
): Map<string, Point> {
  const distance = distancesFrom(edges, focusId);
  const ringOf = (node: GraphNode): number => Math.min(distance.get(node.id) ?? 2, 2);
  const placed = new Map<string, Point>([[focusId, { x: 0, y: 0 }]]);
  const angle = new Map<string, number>();
  for (const ring of [1, 2] as const) {
    const on = nodes.filter((node) => node.id !== focusId && ringOf(node) === ring);
    if (ring === 2) {
      // Beside the node inside it it is linked to: by the angle of the first such.
      const inner = (node: GraphNode): number => {
        for (const edge of edges) {
          const other =
            edge.sourceId === node.id
              ? edge.targetId
              : edge.targetId === node.id
                ? edge.sourceId
                : undefined;
          const at = other === undefined ? undefined : angle.get(other);
          if (at !== undefined) return at;
        }
        return Number.POSITIVE_INFINITY;
      };
      const order = new Map(on.map((node) => [node.id, inner(node)]));
      on.sort((a, b) => (order.get(a.id) ?? 0) - (order.get(b.id) ?? 0));
    }
    on.forEach((node, index) => {
      // Start at the top and go round clockwise; the outer ring half a step on.
      const turn = (index + (ring === 2 ? 0.5 : 0)) / on.length;
      const at = -Math.PI / 2 + turn * 2 * Math.PI;
      angle.set(node.id, at);
      const far = RING[ring] * radius;
      placed.set(node.id, { x: Math.cos(at) * far, y: Math.sin(at) * far });
    });
  }
  return placed;
}

/** A title cut to `letters` (whole graphemes), with an ellipsis where it was cut. */
export function cutLabel(title: string, letters: number): string {
  const parts = [...new Intl.Segmenter().segment(title)].map((part) => part.segment);
  return parts.length <= letters ? title : `${parts.slice(0, letters - 1).join('')}…`;
}
