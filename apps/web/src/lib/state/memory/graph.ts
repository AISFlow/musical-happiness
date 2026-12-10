/**
 * The knowledge graph of a workspace, for the backend in memory, as the
 * server answers it (`getWorkspaceGraph`, crates/server/src/app/workspace_graph.rs):
 * the boards, wikis and courses the reader reads, their cards, pages and
 * units, what their bodies name and what their card relations say; never a
 * diary, a template or what the reader does not read, and nothing of the
 * reader's own space. The most linked come first, then those changed last,
 * to the limit. A local graph (`focusId`) is what is one link or two away
 * from a card, page or unit.
 */
import type { DocNode } from '../../editor/schema.ts';
import { parseRelationValue, type Container } from '../../logic/wire.ts';
import {
  GRAPH_DEFAULT_LIMIT,
  GRAPH_LOCAL_MAX_NODES,
  GRAPH_NODE_KINDS,
  type GraphEdge,
  type GraphNode,
  type GraphNodeKind,
  type GraphQuery,
  type WorkspaceGraph,
} from '../graph-types.ts';

import { reads } from './container-access.ts';
import { fail } from './refuse.ts';
import { checkWorkspace, ownSpaceOf } from './spaces.ts';
import type { StoredBlock, World } from './world.ts';

type ContainerKind = GraphNode['containerKind'];

/** The kind of node of the blocks of each kind of container. */
const BLOCK_KIND: Record<ContainerKind, GraphNodeKind> = {
  board: 'card',
  wiki: 'page',
  course: 'unit',
  journal: 'journal_entry',
};

/** What a body names: its references and transclusions, and the views of boards it shows. */
function linkedIn(node: DocNode | null | undefined): string[] {
  if (!node) return [];
  const attrs = node.attrs ?? {};
  const own =
    (node.type === 'reference' || node.type === 'transclusion') && typeof attrs.id === 'string'
      ? [attrs.id]
      : node.type === 'boardView' && typeof attrs.viewId === 'string'
        ? [attrs.viewId]
        : [];
  return [...own, ...(node.content ?? []).flatMap(linkedIn)];
}

function isContainerKind(kind: string): kind is ContainerKind {
  return kind === 'board' || kind === 'wiki' || kind === 'course' || kind === 'journal';
}

/** The containers of the workspace a graph of `kinds` shows to the reader. */
function readContainers(
  world: World,
  userId: string,
  workspaceId: string,
  kinds: ReadonlySet<GraphNodeKind>,
): Map<string, Container & { kind: ContainerKind }> {
  const read = new Map<string, Container & { kind: ContainerKind }>();
  for (const container of world.containers.values()) {
    const { kind } = container;
    if (container.workspaceId !== workspaceId || !isContainerKind(kind)) continue;
    if (container.isTemplate || !(kinds.has(kind) || kinds.has(BLOCK_KIND[kind]))) continue;
    if (reads(world, userId, container.id)) read.set(container.id, { ...container, kind });
  }
  return read;
}

interface Link {
  source: string;
  target: string;
}

function nodeOf(
  id: string,
  kind: GraphNodeKind,
  title: string,
  container: Container & { kind: ContainerKind },
): GraphNode {
  return {
    id,
    kind,
    title,
    containerId: container.id,
    containerTitle: container.title,
    containerKind: container.kind,
    degree: 0,
  };
}

/** The graph of the workspace as `userId` reads it. */
export function memoryGraph(
  world: World,
  userId: string,
  workspaceId: string,
  query: GraphQuery,
): WorkspaceGraph {
  if (query.focusId !== undefined && query.containerId !== undefined) {
    fail(400, 'a local graph is around a block, not a container');
  }
  if (query.depth !== undefined && query.focusId === undefined) {
    fail(400, 'a depth is of a local graph');
  }
  checkWorkspace(world, userId, workspaceId);
  if (ownSpaceOf(world, userId).id === workspaceId) fail(404, 'no such workspace');
  const kinds = new Set(query.kinds?.length ? query.kinds : GRAPH_NODE_KINDS);
  const read = readContainers(world, userId, workspaceId, kinds);
  const center = query.containerId;
  if (center !== undefined && !read.has(center)) fail(404, 'no such container');

  const candidates = new Map<string, StoredBlock>();
  for (const block of world.blocks.values()) {
    const container = read.get(block.containerId);
    // A card, a page or a unit is of the type its kind of node is called.
    const kind = container ? BLOCK_KIND[container.kind] : undefined;
    if (kind === undefined || block.type !== kind) continue;
    if (block.fields.isTemplate !== true && kinds.has(kind)) {
      candidates.set(block.id, block);
    }
  }
  const links = linksAmong(world, read, candidates, kinds);
  if (query.focusId !== undefined) {
    const limit = Math.min(query.limit ?? GRAPH_LOCAL_MAX_NODES, GRAPH_LOCAL_MAX_NODES);
    const walk = { world, read, candidates, links, kinds, limit };
    return localGraph(walk, query.focusId, query.depth ?? 1);
  }
  const limit = query.limit ?? GRAPH_DEFAULT_LIMIT;
  const around =
    center === undefined
      ? links
      : links.filter(({ source, target }) =>
          [
            candidates.get(source)?.containerId,
            candidates.get(target)?.containerId ?? target,
          ].includes(center),
        );
  return chosenGraph(world, read, candidates, around, { kinds, center, limit });
}

/** Every link the bodies of the candidates (and their comments) make to a candidate or a board's view. */
function linksAmong(
  world: World,
  read: Map<string, Container & { kind: ContainerKind }>,
  candidates: Map<string, StoredBlock>,
  kinds: ReadonlySet<GraphNodeKind>,
): Link[] {
  const endOf = (id: string): string | undefined => {
    if (candidates.has(id)) return id;
    const view = world.blocks.get(id);
    return view?.type === 'view' && read.has(view.containerId) && kinds.has('board')
      ? view.containerId
      : undefined;
  };
  const links: Link[] = [];
  const seenLinks = new Set<string>();
  for (const block of world.blocks.values()) {
    const source = block.type === 'comment' ? block.parentId : block.id;
    if (!candidates.has(source)) continue;
    for (const named of linkedIn(block.body)) {
      const target = endOf(named);
      if (target === undefined || target === source) continue;
      const key = `${source}\0${target}`;
      if (!seenLinks.has(key)) {
        seenLinks.add(key);
        links.push({ source, target });
      }
    }
  }
  return links;
}

interface Walk {
  world: World;
  read: Map<string, Container & { kind: ContainerKind }>;
  candidates: Map<string, StoredBlock>;
  links: readonly Link[];
  kinds: ReadonlySet<GraphNodeKind>;
  limit: number;
}

/**
 * The local graph around `focusId`, a step at a time as the server walks it
 * (crates/server/src/app/workspace_graph/local.rs): each step takes what is
 * one link (or card relation) away from the blocks the last took, the most
 * linked to them first, then those changed last, then the boards their views
 * name; it goes on from the blocks alone.
 */
function localGraph(walk: Walk, focusId: string, depth: 1 | 2): WorkspaceGraph {
  const { world, read, candidates, links, kinds, limit } = walk;
  const focus = candidates.get(focusId);
  if (!focus) fail(404, 'no such block');
  const nodes = new Map<string, GraphNode>();
  let truncated = false;
  const fits = (): boolean => {
    if (nodes.size < limit) return true;
    truncated = true;
    return false;
  };
  const takeBlock = (block: StoredBlock): void => {
    const container = read.get(block.containerId);
    if (container) {
      nodes.set(block.id, nodeOf(block.id, BLOCK_KIND[container.kind], block.title, container));
    }
  };
  takeBlock(focus);
  let frontier = [focus.id];
  for (let hop = 0; hop < depth && frontier.length > 0; hop += 1) {
    const at = new Set(frontier);
    const weight = new Map<string, number>();
    const seenRelations = new Set<string>();
    const related: Link[] = [];
    for (const block of candidates.values()) {
      if (block.type !== 'card') continue;
      for (const link of relationsOf(world, block.id)) {
        if (!at.has(block.id) && !at.has(link.card)) continue;
        const key = `${block.id}\0${link.card}`;
        if (seenRelations.has(key)) continue;
        seenRelations.add(key);
        related.push({ source: block.id, target: link.card });
      }
    }
    for (const { source, target } of [...links, ...related]) {
      const other = at.has(source) ? target : at.has(target) ? source : undefined;
      if (other === undefined || source === target || nodes.has(other)) continue;
      weight.set(other, (weight.get(other) ?? 0) + 1);
    }
    const count = (id: string): number => weight.get(id) ?? 0;
    const found = [...weight.keys()]
      .flatMap((id) => candidates.get(id) ?? [])
      .sort(
        (a, b) => count(b.id) - count(a.id) || b.updatedAt - a.updatedAt || (a.id < b.id ? -1 : 1),
      );
    frontier = [];
    for (const block of found) {
      if (!fits()) break;
      takeBlock(block);
      frontier.push(block.id);
    }
    const containers = [...weight.keys()]
      .filter((id) => {
        const container = read.get(id);
        return container !== undefined && kinds.has(container.kind);
      })
      .sort((a, b) => count(b) - count(a) || (a < b ? -1 : 1));
    for (const id of containers) {
      const container = read.get(id);
      if (!container || !fits()) break;
      nodes.set(id, nodeOf(id, container.kind, container.title, container));
    }
  }
  return withEdges(world, nodes, links, truncated);
}

/** The card relations the card `id` holds, on a board with a relation property. */
function relationsOf(world: World, id: string): ReturnType<typeof parseRelationValue> {
  const card = world.blocks.get(id);
  if (card?.type !== 'card') return [];
  const board = world.containers.get(card.containerId);
  const properties = (card.fields.properties ?? {}) as Record<string, unknown>;
  return (board?.cardProperties ?? [])
    .filter((template) => template.type === 'relation')
    .flatMap((template) => parseRelationValue(properties[template.id]))
    .filter((link) => link.card !== id);
}

interface Choice {
  kinds: ReadonlySet<GraphNodeKind>;
  center: string | undefined;
  limit: number;
}

/** The nodes that fit, the edges between them and their degrees. */
function chosenGraph(
  world: World,
  read: Map<string, Container & { kind: ContainerKind }>,
  candidates: Map<string, StoredBlock>,
  links: readonly Link[],
  { kinds, center, limit }: Choice,
): WorkspaceGraph {
  const linked = new Map<string, number>();
  for (const { source, target } of links) {
    linked.set(source, (linked.get(source) ?? 0) + 1);
    linked.set(target, (linked.get(target) ?? 0) + 1);
  }
  const ranked = [...candidates.values()]
    .filter((block) => center === undefined || block.containerId === center || linked.has(block.id))
    .sort(
      (a, b) =>
        (linked.get(b.id) ?? 0) - (linked.get(a.id) ?? 0) ||
        b.updatedAt - a.updatedAt ||
        (a.id < b.id ? -1 : 1),
    );
  const nodes = new Map<string, GraphNode>();
  let truncated = false;
  const add = (container: Container & { kind: ContainerKind }): boolean => {
    if (!kinds.has(container.kind) || nodes.has(container.id)) return true;
    if (nodes.size >= limit) return false;
    nodes.set(container.id, nodeOf(container.id, container.kind, container.title, container));
    return true;
  };
  const centered = center === undefined ? undefined : read.get(center);
  if (centered) add(centered);
  for (const block of ranked) {
    const container = read.get(block.containerId);
    if (!container) continue;
    const room = kinds.has(container.kind) && !nodes.has(container.id) ? 2 : 1;
    if (nodes.size + room > limit) {
      truncated = true;
      break;
    }
    add(container);
    nodes.set(block.id, nodeOf(block.id, BLOCK_KIND[container.kind], block.title, container));
  }
  // The containers the blocks left room for, the most linked first: every one without a
  // center, and with one those a link joins to a node chosen (a board a page shows a view of).
  const joined = new Set<string>();
  for (const { source, target } of links) {
    if (nodes.has(source)) joined.add(target);
    else if (nodes.has(target)) joined.add(source);
  }
  const rest = [...read.values()]
    .filter((container) => center === undefined || joined.has(container.id))
    .sort(
      (a, b) =>
        (linked.get(b.id) ?? 0) - (linked.get(a.id) ?? 0) ||
        a.title.localeCompare(b.title) ||
        (a.id < b.id ? -1 : 1),
    );
  for (const container of rest) {
    if (add(container)) continue;
    truncated = true;
    break;
  }
  return withEdges(world, nodes, links, truncated);
}

function withEdges(
  world: World,
  nodes: Map<string, GraphNode>,
  links: readonly Link[],
  truncated: boolean,
): WorkspaceGraph {
  const edges = new Map<string, GraphEdge>();
  for (const { source, target } of links) {
    if (nodes.has(source) && nodes.has(target)) {
      edges.set(`${source} ${target} body_link`, {
        sourceId: source,
        targetId: target,
        kind: 'body_link',
      });
    }
  }
  for (const node of nodes.values()) {
    if (node.kind !== 'card') continue;
    for (const link of relationsOf(world, node.id)) {
      if (!nodes.has(link.card)) continue;
      edges.set(`${node.id} ${link.card} ${link.kind}`, {
        sourceId: node.id,
        targetId: link.card,
        kind: 'card_relation',
        relationKind: link.kind,
      });
    }
  }
  const degree = new Map<string, number>();
  for (const edge of edges.values()) {
    for (const end of [edge.sourceId, edge.targetId]) degree.set(end, (degree.get(end) ?? 0) + 1);
  }
  const shown = [...nodes.values()]
    .map((node) => ({ ...node, degree: degree.get(node.id) ?? 0 }))
    .sort(
      (a, b) =>
        b.degree - a.degree ||
        GRAPH_NODE_KINDS.indexOf(a.kind) - GRAPH_NODE_KINDS.indexOf(b.kind) ||
        a.title.localeCompare(b.title) ||
        (a.id < b.id ? -1 : 1),
    );
  return { nodes: shown, edges: [...edges.values()], truncated };
}
