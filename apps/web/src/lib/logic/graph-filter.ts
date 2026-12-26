/**
 * What of a knowledge graph is shown: the kinds of node chosen, only what
 * nothing links or only what much does, and the nodes a search names with
 * what is one link from them. All of it is worked out of the graph that was
 * read; nothing is asked of the server.
 */
import { foldText } from './wiki-text-match.ts';

/** What a filter needs of a node and of an edge (`GraphNode`, `GraphEdge`, state/graph-types.ts). */
interface Node {
  readonly id: string;
  readonly kind: string;
  readonly title: string;
  readonly degree: number;
}
interface Edge {
  readonly sourceId: string;
  readonly targetId: string;
}
export interface Graph<N extends Node, E extends Edge> {
  readonly nodes: readonly N[];
  readonly edges: readonly E[];
}

/** By how much is linked to a node: any, nothing at all, or two links and more. */
export type GraphLinks = 'any' | 'orphans' | 'hubs';

/** From how many links on a node is a hub. */
const HUB_DEGREE = 2;

export interface GraphNarrowing {
  /** The kinds shown; every kind for none. */
  readonly kinds: ReadonlySet<string>;
  readonly links: GraphLinks;
  /** What the titles are looked through for; nothing for a blank one. */
  readonly search: string;
  /** Only what the search names and what is one link from it, the rest not merely dimmed. */
  readonly isolated: boolean;
}

export const EVERYTHING: GraphNarrowing = {
  kinds: new Set(),
  links: 'any',
  search: '',
  isolated: false,
};

/** Whether something is left out by it: a search alone leaves nothing out. */
export function narrows({ kinds, links, search, isolated }: GraphNarrowing): boolean {
  return kinds.size > 0 || links !== 'any' || (isolated && search.trim() !== '');
}

/**
 * The nodes as much linked as they are in the whole graph (`whole`, by
 * identifier). An answer about some kinds, or about one container, counts the
 * links it holds itself: a card only a page names would be an orphan there. So a
 * hub may be drawn, as large as it is in the whole graph, with no line to it.
 */
export function linkedAsWhole<N extends Node>(
  nodes: readonly N[],
  whole: ReadonlyMap<string, number>,
): N[] {
  return nodes.map((node) => {
    const degree = Math.max(node.degree, whole.get(node.id) ?? 0);
    return degree === node.degree ? node : { ...node, degree };
  });
}

/** What a search lights: the nodes whose title has it, and with them what is one link away. */
export interface GraphFound {
  readonly matches: ReadonlySet<string>;
  readonly near: ReadonlySet<string>;
}

export interface NarrowedGraph<N extends Node, E extends Edge> extends Graph<N, E> {
  /** None where nothing is searched for. */
  readonly found: GraphFound | undefined;
}

/** How many nodes of each kind there are, in the order of `kinds`; a kind with none is left out. */
export function kindCounts<K extends string>(
  nodes: readonly { readonly kind: K }[],
  kinds: readonly K[],
): { kind: K; count: number }[] {
  const counts = new Map<K, number>();
  for (const { kind } of nodes) counts.set(kind, (counts.get(kind) ?? 0) + 1);
  return kinds.flatMap((kind) => {
    const count = counts.get(kind);
    return count === undefined ? [] : [{ kind, count }];
  });
}

const isOrphan = (node: Pick<Node, 'degree'>): boolean => node.degree === 0;
const isHub = (node: Pick<Node, 'degree'>): boolean => node.degree >= HUB_DEGREE;

const LINKED: Record<GraphLinks, (node: Node) => boolean> = {
  any: () => true,
  orphans: isOrphan,
  hubs: isHub,
};

/** The nodes `keep` lets in, and the edges between two of them. */
function only<N extends Node, E extends Edge>(
  graph: Graph<N, E>,
  keep: (node: N) => boolean,
): Graph<N, E> {
  const nodes = graph.nodes.filter(keep);
  if (nodes.length === graph.nodes.length) return graph;
  const ids = new Set(nodes.map((node) => node.id));
  const edges = graph.edges.filter((edge) => ids.has(edge.sourceId) && ids.has(edge.targetId));
  return { nodes, edges };
}

/** What the search names in the graph; none for a blank one. */
function foundIn(graph: Graph<Node, Edge>, search: string): GraphFound | undefined {
  const wanted = foldText(search.trim());
  if (wanted === '') return undefined;
  const matches = new Set(
    graph.nodes.filter((node) => foldText(node.title).includes(wanted)).map((node) => node.id),
  );
  const near = new Set(matches);
  for (const { sourceId, targetId } of graph.edges) {
    if (matches.has(sourceId)) near.add(targetId);
    if (matches.has(targetId)) near.add(sourceId);
  }
  return { matches, near };
}

/** The part of the graph the narrowing shows; a kind it names that the graph has none of is no matter. */
export function narrowGraph<N extends Node, E extends Edge>(
  graph: Graph<N, E>,
  { kinds, links, search, isolated }: GraphNarrowing,
): NarrowedGraph<N, E> {
  const here = new Set(graph.nodes.map((node) => node.kind).filter((kind) => kinds.has(kind)));
  const linked = LINKED[links];
  const shown = only(graph, (node) => (here.size === 0 || here.has(node.kind)) && linked(node));
  const found = foundIn(shown, search);
  const { nodes, edges } =
    found && isolated ? only(shown, (node) => found.near.has(node.id)) : shown;
  return { nodes, edges, found };
}

/** What is shown of the graph, counted. */
export interface GraphStats {
  readonly visible: number;
  readonly total: number;
  readonly edges: number;
  readonly orphans: number;
}

export function graphStats(
  shown: Graph<Node, Edge>,
  whole: Pick<Graph<Node, Edge>, 'nodes'>,
): GraphStats {
  return {
    visible: shown.nodes.length,
    total: whole.nodes.length,
    edges: shown.edges.length,
    orphans: shown.nodes.filter(isOrphan).length,
  };
}
