/** What of a knowledge graph is shown (logic/graph-filter.ts), and what is counted of it. */
import { describe, expect, it } from 'vitest';

import {
  EVERYTHING,
  graphStats,
  kindCounts,
  narrowGraph,
  narrows,
  type GraphNarrowing,
} from '$lib/logic/graph-filter.ts';

const node = (id: string, kind: string, title: string, degree: number) => ({
  id,
  kind,
  title,
  degree,
});
const edge = (sourceId: string, targetId: string) => ({ sourceId, targetId });

/** A hub with two neighbors, one of which leads on; and a page nothing links. */
const GRAPH = {
  nodes: [
    node('hub', 'page', 'Road plan', 2),
    node('near', 'card', 'Survey', 2),
    node('leaf', 'page', 'Log', 1),
    node('far', 'card', 'Budget', 1),
    node('alone', 'page', 'Alone', 0),
  ],
  edges: [edge('near', 'hub'), edge('leaf', 'hub'), edge('far', 'near')],
};
const show = (change: Partial<GraphNarrowing>) => narrowGraph(GRAPH, { ...EVERYTHING, ...change });
const ids = (nodes: readonly { id: string }[]) => nodes.map((each) => each.id);
const kinds = (...names: string[]) => new Set(names);

describe('the graph narrowed', () => {
  it('is the whole of it while nothing is chosen', () => {
    const shown = show({});
    expect(shown.nodes).toBe(GRAPH.nodes);
    expect(shown.edges).toBe(GRAPH.edges);
    expect(shown.found).toBeUndefined();
    expect(narrows(EVERYTHING)).toBe(false);
  });

  it('has the kinds chosen and the edges between them', () => {
    const shown = show({ kinds: kinds('card') });
    expect(ids(shown.nodes)).toEqual(['near', 'far']);
    expect(shown.edges).toEqual([edge('far', 'near')]);
    expect(ids(show({ kinds: kinds('card', 'page') }).nodes)).toHaveLength(5);
  });

  it('takes no notice of a kind that is not in it', () => {
    expect(show({ kinds: kinds('unit') }).nodes).toHaveLength(5);
    expect(ids(show({ kinds: kinds('unit', 'card') }).nodes)).toEqual(['near', 'far']);
  });

  it('has only what nothing links, or only what two links and more do', () => {
    expect(ids(show({ links: 'orphans' }).nodes)).toEqual(['alone']);
    expect(ids(show({ links: 'hubs' }).nodes)).toEqual(['hub', 'near']);
    // How much a node is linked is its own, not of what is left of the graph.
    expect(ids(show({ links: 'orphans', kinds: kinds('card') }).nodes)).toEqual([]);
  });
});

describe('a search', () => {
  it('lights what it names and what is one link away, and leaves nothing out', () => {
    const { nodes, found } = show({ search: ' ROAD ' });
    expect(nodes).toHaveLength(5);
    expect([...(found?.matches ?? [])]).toEqual(['hub']);
    expect([...(found?.near ?? [])].sort()).toEqual(['hub', 'leaf', 'near']);
    expect(show({ search: '  ' }).found).toBeUndefined();
  });

  it('isolated, leaves out all that is further', () => {
    const shown = show({ search: 'road', isolated: true });
    expect(ids(shown.nodes)).toEqual(['hub', 'near', 'leaf']);
    expect(shown.edges).toEqual([edge('near', 'hub'), edge('leaf', 'hub')]);
    expect(narrows({ ...EVERYTHING, search: 'road', isolated: true })).toBe(true);
  });

  it('that names nothing leaves nothing when isolated, and all of it when it is blank', () => {
    expect(show({ search: 'zebra', isolated: true }).nodes).toEqual([]);
    expect(show({ search: '', isolated: true }).nodes).toHaveLength(5);
  });

  it('looks in what the kinds chosen leave', () => {
    const { nodes, found } = show({ search: 'road', isolated: true, kinds: kinds('page') });
    expect(ids(nodes)).toEqual(['hub', 'leaf']);
    expect([...(found?.near ?? [])]).toEqual(['hub', 'leaf']);
  });
});

describe('the counts', () => {
  it('are of each kind there is, in the order given', () => {
    expect(kindCounts(GRAPH.nodes, ['board', 'card', 'page'])).toEqual([
      { kind: 'card', count: 2 },
      { kind: 'page', count: 3 },
    ]);
  });

  it('are of what is shown, out of all', () => {
    expect(graphStats(show({}), GRAPH)).toEqual({ visible: 5, total: 5, edges: 3, orphans: 1 });
    expect(graphStats(show({ kinds: kinds('card') }), GRAPH)).toEqual({
      visible: 2,
      total: 5,
      edges: 1,
      orphans: 0,
    });
  });

  it('hold no container an orphan that nothing can link to', () => {
    const roots = ['wiki', 'course', 'journal', 'board'];
    const graph = {
      nodes: [
        ...roots.map((kind) => node(kind, kind, 'Root', 0)),
        ...['page', 'card', 'unit'].map((kind) => node(kind, kind, 'Alone', 0)),
      ],
      edges: [],
    };
    const orphans = narrowGraph(graph, { ...EVERYTHING, links: 'orphans' });
    expect(ids(orphans.nodes)).toEqual(['board', 'page', 'card', 'unit']);
    expect(graphStats(graph, graph).orphans).toBe(4);
  });
});
