<!--
  The local graph of a card, page or unit (`getWorkspaceGraph` with `focusId`):
  it in the middle, what is one link away around it, and with "2 hops" what
  is two away on a wider ring (local-layout.ts). Fetched on demand by the
  screen that shows it (the wiki's rail).

  Each node is a link to where it is shown (`hrefOf`): a press opens it there
  (`onOpen`), with Cmd or Ctrl beside the page shown (`beside`); the screen
  says what it does. A block the reader may not see (none, in the trash, a
  diary's entry) has no graph to show, and says so as for none. The full
  graph is a link away.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Point } from '$lib/logic/viewport.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { GraphNode, WorkspaceGraph } from '$lib/state/graph-types.ts';
  import { asksBeside } from '$lib/state/split-pane.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { cutLabel, layoutLocal } from './local-layout.ts';
  import { KIND_NAMES } from './texts.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    /** The card, page or unit the graph is around. */
    focusId: string;
    hrefOf: (node: GraphNode) => string;
    /** Opens a node, beside the page shown where `beside`. Returning `false` keeps the browser's default click handling. */
    onOpen: (node: GraphNode, beside: boolean) => boolean;
    /** The address of the whole graph. */
    fullHref: string;
  }

  let { workspace, workspaceId, focusId, hrefOf, onOpen, fullHref }: Props = $props();

  /** Half the side of the picture, in its own units. */
  const RADIUS = 120;
  const MARGIN = 28;
  const LABEL_LETTERS = 12;

  let depth = $state<1 | 2>(1);
  let reloads = $state(0);
  let graph = $state.raw<WorkspaceGraph | undefined>();
  let status = $state<'loading' | 'ready' | 'unseen' | 'failed'>('loading');

  /** What is asked for: anew whenever the focus or the depth changes, or "Try again" is pressed. */
  const asking = $derived({ query: { focusId, depth }, reloads });

  /** Which answer is the last asked for; an earlier one that comes after it is dropped. */
  let asked = 0;
  $effect(() => {
    const graphs = workspace.backend.graph;
    const { query } = asking;
    if (!graphs) {
      status = 'unseen';
      return;
    }
    const turn = (asked += 1);
    const stop = new AbortController();
    status = 'loading';
    graphs.read(workspaceId, query, stop.signal).then(
      (answer) => {
        if (turn !== asked) return;
        graph = answer;
        status = 'ready';
      },
      (error: unknown) => {
        if (turn !== asked || stop.signal.aborted) return;
        graph = undefined;
        status = isBackendError(error) && error.status === 404 ? 'unseen' : 'failed';
      },
    );
    return () => {
      stop.abort();
    };
  });

  const shown = $derived(graph?.nodes.some((node) => node.id === focusId) ? graph : undefined);
  const places = $derived(
    shown ? layoutLocal(shown.nodes, shown.edges, focusId, RADIUS) : new Map<string, Point>(),
  );
  const side = (RADIUS + MARGIN) * 2;

  function press(event: MouseEvent, node: GraphNode): void {
    if (event.button !== 0 || event.shiftKey || event.altKey) return;
    if (node.id === focusId) {
      event.preventDefault();
      return;
    }
    if (onOpen(node, asksBeside(event))) event.preventDefault();
  }
</script>

<section class="local" data-testid="local-graph" aria-busy={status === 'loading'}>
  <div class="tools">
    <div class="depths" role="group" aria-label={m.graph_local_depth()}>
      {#each [1, 2] as const as hops (hops)}
        <button
          type="button"
          class="depth"
          aria-pressed={depth === hops}
          data-testid="local-graph-depth-{hops}"
          onclick={() => {
            depth = hops;
          }}
        >
          {hops === 1 ? m.graph_local_one() : m.graph_local_two()}
        </button>
      {/each}
    </div>
    <a class="full" href={fullHref} data-testid="local-graph-full">
      {m.graph_local_open_all()}
    </a>
  </div>

  {#if status === 'failed'}
    <p class="said" role="alert">
      {m.graph_failed()}
      <button
        type="button"
        class="retry"
        onclick={() => {
          reloads += 1;
        }}
      >
        {m.graph_retry()}
      </button>
    </p>
  {:else if status === 'unseen'}
    <p class="said">{m.graph_local_unseen()}</p>
  {:else if !shown}
    <p class="said" role="status">{m.app_loading()}</p>
  {:else if shown.nodes.length < 2}
    <p class="said">{m.graph_no_links()}</p>
  {:else}
    {#if shown.truncated}
      <p class="said small" role="status">
        {m.graph_local_truncated({ count: shown.nodes.length })}
      </p>
    {/if}
    <svg
      class="picture"
      viewBox="{-side / 2} {-side / 2} {side} {side}"
      role="group"
      aria-label={m.graph_picture({ nodes: shown.nodes.length, edges: shown.edges.length })}
      data-testid="local-graph-picture"
    >
      {#each shown.edges as edge (`${edge.sourceId} ${edge.targetId} ${edge.kind} ${edge.relationKind ?? ''}`)}
        {@const from = places.get(edge.sourceId)}
        {@const to = places.get(edge.targetId)}
        {#if from && to}
          <line
            x1={from.x}
            y1={from.y}
            x2={to.x}
            y2={to.y}
            class="edge"
            stroke-width={edge.kind === 'card_relation' ? 1.5 : 1}
            stroke-dasharray={edge.kind === 'card_relation' ? '4 3' : undefined}
          />
        {/if}
      {/each}
      {#each shown.nodes as node (node.id)}
        {@const at = places.get(node.id)}
        {@const center = node.id === focusId}
        {#if at}
          <a
            href={hrefOf(node)}
            class="node"
            aria-label={m.graph_node_place({
              kind: KIND_NAMES[node.kind](),
              container: node.title || node.containerTitle,
            })}
            aria-current={center ? 'page' : undefined}
            data-testid="local-graph-node"
            data-node-id={node.id}
            onclick={(event) => {
              press(event, node);
            }}
          >
            <circle cx={at.x} cy={at.y} r={center ? 9 : 6} class={['dot', center && 'center']} />
            <text x={at.x} y={at.y + (center ? 22 : 17)} text-anchor="middle" class="label">
              {cutLabel(node.title || node.containerTitle, LABEL_LETTERS)}
            </text>
          </a>
        {/if}
      {/each}
    </svg>
  {/if}
</section>

<style>
  .local {
    display: flex;
    min-height: 0;
    flex-direction: column;
    gap: 0.5rem;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .depths {
    display: flex;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0.125rem;
  }
  .depth,
  .full {
    display: inline-flex;
    align-items: center;
    min-height: 2rem;
    border-radius: var(--radius-sm);
    padding: 0 0.625rem;
    font-size: 0.75rem;
    font-weight: 500;
    color: var(--muted-foreground);
  }
  .depth[aria-pressed='true'] {
    background: var(--muted);
    color: var(--foreground);
  }
  .depth:hover,
  .full:hover {
    color: var(--foreground);
  }
  .full {
    margin-inline-start: auto;
    font-weight: 400;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .depth:focus-visible,
  .full:focus-visible,
  .retry:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  @media (pointer: coarse) {
    .depth,
    .full {
      min-height: 2.75rem;
    }
  }
  .said {
    margin: 0;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .small {
    font-size: 0.75rem;
  }
  .retry {
    margin-inline-start: 0.25rem;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .picture {
    width: 100%;
    height: auto;
  }
  .edge {
    stroke: var(--border);
  }
  .dot {
    fill: var(--muted-foreground);
  }
  .dot.center {
    fill: var(--primary);
  }
  .label {
    fill: var(--foreground);
    font-size: 10px;
  }
  .node {
    outline: none;
  }
  .node:focus-visible circle {
    stroke: var(--ring);
    stroke-width: 3px;
  }
  .node:hover circle {
    stroke: var(--ring);
    stroke-width: 2px;
  }
</style>
