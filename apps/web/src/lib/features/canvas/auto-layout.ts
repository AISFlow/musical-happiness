/**
 * The elements of a canvas laid out in ranks along their arrows, from top to
 * bottom or from left to right, by dagre. What a frame holds stays in it: it
 * is laid out as a group, and the frame drawn around it anew. The whole stays
 * where it was, by its top left corner. Fetched when it is first asked for.
 */
import { Graph, layout } from '@dagrejs/dagre';

import { around, heldBy, type Boxes } from '$lib/logic/canvas-arrange.ts';
import type { Box } from '$lib/logic/canvas-items.ts';

export type Direction = 'TB' | 'LR';

/** The room between two elements of a rank, and between two ranks. */
const NODE_GAP = 32;
const RANK_GAP = 72;

const area = ({ width, height }: Box) => width * height;

/** The smallest frame that holds each element of `boxes`: an element's group. */
function groupsOf(boxes: Boxes, isFrame: (id: string) => boolean): Map<string, string> {
  const groups = new Map<string, string>();
  const bySize = [...boxes]
    .filter(([id]) => isFrame(id))
    .sort(([, one], [, other]) => area(one) - area(other));
  for (const [frameId, frame] of bySize) {
    for (const id of heldBy(frame, boxes)) {
      const held = boxes.get(id);
      // Of two frames of one size neither holds the other.
      if (held && !groups.has(id) && !(isFrame(id) && area(held) >= area(frame))) {
        groups.set(id, frameId);
      }
    }
  }
  return groups;
}

/** Where each of `boxes` goes, `links` leading from rank to rank. */
export function autoLayout(
  boxes: Boxes,
  isFrame: (id: string) => boolean,
  links: Iterable<readonly [from: string, to: string]>,
  direction: Direction,
): Map<string, Box> {
  const before = around(boxes.values());
  const graph = new Graph({ compound: true });
  graph.setGraph({ rankdir: direction, nodesep: NODE_GAP, ranksep: RANK_GAP });
  graph.setDefaultEdgeLabel(() => ({}));
  for (const [id, { width, height }] of boxes) graph.setNode(id, { width, height });
  const groups = groupsOf(boxes, isFrame);
  for (const [id, frameId] of groups) graph.setParent(id, frameId);
  const holding = new Set(groups.values());
  for (const [from, to] of links) {
    // dagre ranks the elements, not the groups: an arrow of a frame that holds some is not followed.
    if (boxes.has(from) && boxes.has(to) && !holding.has(from) && !holding.has(to)) {
      graph.setEdge(from, to);
    }
  }
  layout(graph);
  const laid = new Map<string, Box>();
  for (const id of boxes.keys()) {
    const { x = 0, y = 0, width = 0, height = 0 } = graph.node(id) as Partial<Box>;
    laid.set(id, { x: x - width / 2, y: y - height / 2, width, height });
  }
  const after = around(laid.values());
  if (!before || !after) return laid;
  const [dx, dy] = [before.x - after.x, before.y - after.y];
  return new Map([...laid].map(([id, box]) => [id, { ...box, x: box.x + dx, y: box.y + dy }]));
}
