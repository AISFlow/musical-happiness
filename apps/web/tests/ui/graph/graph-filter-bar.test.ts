/**
 * The bar that narrows the knowledge graph (`GraphFilterBar`), and the search
 * that lights it, on the graph's page (`WorkspaceGraphPage`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import WorkspaceGraphPage from '$lib/features/graph/WorkspaceGraphPage.svelte';
import type { GraphEdge, GraphNode, WorkspaceGraph } from '$lib/state/graph-types.ts';

import { setup } from '../../state/support.ts';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function node(id: string, kind: 'card' | 'page', title: string, degree: number): GraphNode {
  const containerKind = kind === 'card' ? 'board' : 'wiki';
  return { id, kind, title, degree, containerId: containerKind, containerTitle: '', containerKind };
}
const edge = (sourceId: string, targetId: string): GraphEdge => ({
  sourceId,
  targetId,
  kind: 'body_link',
});
const GRAPH: WorkspaceGraph = {
  nodes: [
    node('hub', 'page', 'Road plan', 2),
    node('near', 'card', 'Survey', 2),
    node('leaf', 'page', 'Log', 1),
    node('far', 'card', 'Budget', 1),
    node('alone', 'page', 'Alone', 0),
  ],
  edges: [edge('near', 'hub'), edge('leaf', 'hub'), edge('far', 'near')],
  truncated: false,
};

async function page(answers: (kinds: readonly string[] | undefined) => WorkspaceGraph) {
  const { workspace, backend, world } = setup();
  vi.spyOn(backend.graph, 'read').mockImplementation((_id, query) =>
    Promise.resolve(answers(query.kinds)),
  );
  render(WorkspaceGraphPage, {
    workspace,
    workspaceId: world.workspace.id,
    hrefOf: () => '#node',
    onOpen: vi.fn(),
  });
  await screen.findAllByTestId('graph-node');
}

const nodes = (having = ''): (string | null)[] =>
  [...document.querySelectorAll(`[data-node-id]${having}`)].map((each) =>
    each.getAttribute('data-node-id'),
  );
const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));
const search = (value: string) =>
  fireEvent.input(screen.getByTestId('graph-search'), { target: { value } });
const stats = () => screen.getByTestId('graph-stats').textContent.trim();

describe('the bar of the graph', () => {
  it('has a chip for each kind there is, counted, and shows the kinds chosen', async () => {
    await page(() => GRAPH);
    expect(screen.getByTestId('graph-kind-page')).toHaveTextContent(/Page\s*3/);
    expect(screen.getByTestId('graph-kind-card')).toHaveTextContent(/Card\s*2/);
    expect(screen.queryByTestId('graph-kind-unit')).toBeNull();
    expect(stats()).toBe('Nodes 5/5 · Links 3 · Orphans 1');

    await press('graph-kind-card');
    expect(screen.getByTestId('graph-kind-card')).toHaveAttribute('aria-pressed', 'true');
    expect(nodes()).toEqual(['near', 'far']);
    expect(stats()).toBe('Nodes 2/5 · Links 1 · Orphans 0');
    await press('graph-kind-page');
    expect(nodes()).toHaveLength(5);
    await press('graph-narrow-clear');
    expect(screen.getByTestId('graph-kind-card')).toHaveAttribute('aria-pressed', 'false');
    expect(screen.queryByTestId('graph-narrow-clear')).toBeNull();
  });

  it('shows orphans or hubs, the one in the place of the other', async () => {
    await page(() => GRAPH);
    await press('graph-orphans');
    expect(nodes()).toEqual(['alone']);
    await press('graph-hubs');
    expect(screen.getByTestId('graph-orphans')).toHaveAttribute('aria-pressed', 'false');
    expect(nodes()).toEqual(['hub', 'near']);
    await press('graph-hubs');
    expect(nodes()).toHaveLength(5);
  });

  it('says so where nothing fits, and shows everything again', async () => {
    await page(() => GRAPH);
    await press('graph-kind-card');
    await press('graph-orphans');
    const none = screen.getByTestId('graph-narrow-none');
    expect(nodes()).toEqual([]);
    const all = none.querySelector('button');
    if (!all) throw new Error('missing button');
    await fireEvent.click(all);
    expect(nodes()).toHaveLength(5);
  });

  it('calls no node an orphan that is linked from what another kind of container has', async () => {
    const boards: WorkspaceGraph = {
      nodes: [node('near', 'card', 'Survey', 0), node('new', 'card', 'New', 0)],
      edges: [],
      truncated: false,
    };
    await page((kinds) => (kinds ? boards : GRAPH));
    await press('graph-hubs');
    await press('graph-filter-boards');
    await waitFor(() => {
      expect(nodes()).toEqual(['near', 'new']);
    });
    // What was chosen of the other graph is chosen no more.
    expect(screen.getByTestId('graph-hubs')).toHaveAttribute('aria-pressed', 'false');
    await press('graph-orphans');
    expect(nodes()).toEqual(['new']);
  });
});

describe('the search of the graph', () => {
  it('lights what it names as it is typed, and dims what is not beside it', async () => {
    await page(() => GRAPH);
    expect(screen.getByTestId('graph-isolate')).toBeDisabled();
    await search('road');
    expect(nodes('[data-match]')).toEqual(['hub']);
    expect(nodes('[data-dim]')).toEqual(['far', 'alone']);
    expect(nodes()).toHaveLength(5);
    expect(stats()).toMatch(/^1 found/);
    await search('');
    expect(nodes('[data-dim]')).toEqual([]);
  });

  it('isolates what it names with what is beside it, until it is emptied', async () => {
    await page(() => GRAPH);
    await search('road');
    await press('graph-isolate');
    expect(nodes()).toEqual(['hub', 'near', 'leaf']);
    await search('');
    expect(nodes()).toHaveLength(5);
    expect(screen.getByTestId('graph-isolate')).toHaveAttribute('aria-pressed', 'false');
  });

  it('selects on Enter also a node that is left out, and shows it', async () => {
    await page(() => GRAPH);
    await press('graph-kind-card');
    await search('alone');
    const form = screen.getByTestId('graph-search').closest('form');
    if (!form) throw new Error('missing form');
    await fireEvent.submit(form);
    expect(nodes('[data-selected]')).toEqual(['alone']);
    expect(await screen.findByTestId('graph-summary')).toBeInTheDocument();
  });
});
