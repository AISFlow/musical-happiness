<!--
  What a transclusion shows (transclusion.ts draws its place; this is mounted
  there by TransclusionHost.svelte): a bar with the title of what it names, the
  heading whose part it shows, and a link that opens the whole, and below it
  the body, or its part below the heading, drawn for reading.

  It is read for the reader (`Transcluded`): what they may not see (none, in
  the trash, not theirs, a diary's entry) says so in the same words as a
  transclusion that names nothing, never what or why. One that shows a body
  around it is a cycle and says so without reading anything; one deeper than
  two is its bar alone, a link (transclusion-parts.ts). A heading the body no
  longer has says so.

  The link opens the whole where its title would; with Cmd or Ctrl, beside the
  page shown, where the wiki on screen opens it so (`splitOpener`), else as
  the browser opens a link so. The transclusions in what is shown are drawn
  through `nested`, one body further in.

  In a talk (`roomView`) it is what the room sees of the body. The heading is
  looked for in that, and not named in the bar: one with a note in its line is
  held here with the note.
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import { viewerLinkOf } from '$lib/components/file-viewer/viewing.svelte.ts';
  import { readOnlyViews } from '$lib/editor/board-view-read.ts';
  import { plainText } from '$lib/editor/body-text.ts';
  import BodyView from '$lib/editor/BodyView.svelte';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { sectionOf, type TransclusionVerdict } from '$lib/editor/transclusion-parts.ts';
  import type {
    MountTransclusion,
    RoomView,
    TranscludedTarget,
  } from '$lib/editor/transclusion-read.ts';
  import { bodyReferences } from '$lib/features/card/body-references.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
  import { fileSourceOf } from '$lib/state/file-source.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import { asksBeside, splitOpener } from '$lib/state/split-pane.svelte.ts';
  import {
    acquireTranscluded,
    isTranscludedKind,
    type TranscludedLease,
  } from '$lib/state/transcluded.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    target: TranscludedTarget;
    verdict: TransclusionVerdict;
    /** Draws the transclusions of what is shown, one body further in. */
    nested: MountTransclusion;
    /** Given in a talk. */
    roomView?: RoomView | undefined;
  }

  let { workspace, target, verdict, nested, roomView }: Props = $props();

  const titles = $derived(referenceTitles(workspace));
  const resolveUser = (userId: string): string =>
    workspace.userName(userId) ?? m['centerPanel.unknown-user']();

  let held = $state.raw<TranscludedLease | undefined>(undefined);
  let deepState = $state<'loading' | 'shown' | 'unseen' | 'failed'>('loading');
  let deepTurn = 0;
  let stopped = false;

  /** Resolves title-only metadata for depth-capped (`deep`) transclusions without fetching the body. */
  async function loadDeep(): Promise<void> {
    const mine = ++deepTurn;
    deepState = 'loading';
    const seen = await titles.seen(target.id);
    if (stopped || mine !== deepTurn) return;
    const block = titles.of(target.id);
    if (!seen || !block || !isTranscludedKind(block.kind)) {
      deepState = !seen && titles.isUnanswered(target.id) ? 'failed' : 'unseen';
      return;
    }
    deepState = 'shown';
  }

  // Read once drawn (a cycle reads nothing; depth-capped reads title only), and release on unmount.
  onMount(() => {
    const initial = untrack(() => verdict);
    if (initial === 'deep') {
      void loadDeep();
      return () => {
        stopped = true;
        deepTurn += 1;
      };
    }
    if (initial === 'shown') {
      const lease = acquireTranscluded(workspace, target.id);
      held = lease;
      void lease.ensure();
      return () => {
        stopped = true;
        lease.release();
        held = undefined;
      };
    }
    return undefined;
  });

  const readState = $derived(held?.read.state);
  const live = $derived(verdict === 'cycle' ? undefined : titles.of(target.id));
  const revoked = $derived(verdict !== 'cycle' && live === null && !titles.isUnanswered(target.id));
  const status = $derived.by(() => {
    if (verdict === 'cycle') return 'cycle';
    if (revoked) return 'unseen';
    if (verdict === 'deep') return deepState;
    return readState?.status ?? 'loading';
  });
  /** Live target metadata; never falls back to stale `state.block` once revoked. */
  const linked = $derived(status === 'shown' ? (live ?? undefined) : undefined);
  const title = $derived(linked ? linked.title || m.editor_reference_untitled() : '');
  const href = $derived(linked ? titles.places?.href(linked) : undefined);

  // Immediately clear and stop watching when access to the target or container is revoked.
  $effect(() => {
    if (!revoked) return;
    untrack(() => {
      held?.read.unsee();
      if (verdict === 'deep') deepState = 'unseen';
    });
  });

  // Automatically recover a transiently failed transclusion once `referenceTitles` resolves it.
  let hadLive = false;
  $effect(() => {
    if (!live) {
      hadLive = false;
      return;
    }
    if (hadLive) return;
    hadLive = true;
    const kind = live.kind;
    untrack(() => {
      if (verdict === 'deep' && deepState === 'failed') {
        deepState = isTranscludedKind(kind) ? 'shown' : 'unseen';
      } else if (verdict === 'shown' && held?.read.state.status === 'failed') {
        void held.retry();
      }
    });
  });

  /** The words of a heading as they are in the body shown: named with a note in its line, without it. */
  function headingIn(heading: string): string {
    if (!roomView) return heading;
    const line = { type: 'heading', content: [{ type: 'text', text: heading }] };
    return plainText(roomView({ type: 'doc', content: [line] }) ?? { type: 'doc' });
  }

  /** The document shown: the whole body, the part below the heading, or `missing` for a heading it has not. */
  const shown = $derived.by((): DocNode | null | 'missing' => {
    if (status !== 'shown' || readState?.status !== 'shown') return null;
    const body = roomView ? roomView(readState.body) : readState.body;
    if (target.heading === undefined) return body;
    const part = sectionOf(body, headingIn(target.heading), resolveUser);
    return part ? { type: 'doc', content: part } : 'missing';
  });

  const files = $derived.by(() => {
    const containerId = linked?.containerId;
    if (!containerId) return undefined;
    const base = fileSourceOf(
      workspace.backend,
      () => containerId,
      (error) => {
        workspace.report('load', error);
      },
    );
    return { ...base, view: viewerLinkOf(base) };
  });

  const references = $derived(bodyReferences({ workspace }, target.id));
  const host = $derived({ mount: nested });
  const boards = $derived(embeddedBoards(workspace).host);
  const boardViews = $derived(roomView ? readOnlyViews(boards) : boards);

  function retry(): void {
    if (verdict === 'deep') void loadDeep();
    else void held?.retry();
  }

  function open(event: MouseEvent): void {
    if (!linked) return;
    if (asksBeside(event)) {
      // Beside the page shown where the wiki opens it so; else the browser's new tab.
      if (splitOpener(workspace).open?.(target.id)) event.preventDefault();
      return;
    }
    event.preventDefault();
    titles.places?.open(linked);
  }
</script>

<section
  class="transclusion"
  data-testid="transclusion"
  data-transclusion-state={status}
  aria-label={linked ? m.editor_transclusion_label({ title }) : undefined}
>
  {#if status === 'cycle'}
    <p class="said">{m.editor_transclusion_cycle()}</p>
  {:else if status === 'unseen'}
    <p class="said" data-transclusion-state="unseen">{m.editor_transclusion_unseen()}</p>
  {:else if status === 'failed'}
    <p class="said" role="alert">
      {m.app_problem_load()}
      <button type="button" class="retry" onclick={retry}>{m.app_retry()}</button>
    </p>
  {:else if status === 'loading' || !linked}
    <p class="said" role="status">{m.app_loading()}</p>
  {:else}
    <header class="bar">
      <span class="title">
        {#if linked.icon}<span aria-hidden="true">{linked.icon}</span>{/if}
        {title}
      </span>
      {#if target.heading !== undefined && !roomView}
        <span class="badge" data-testid="transclusion-heading"># {target.heading}</span>
      {/if}
      <a class="open" {href} onclick={open} data-testid="transclusion-open">
        {m.editor_transclusion_open()}
      </a>
    </header>
    {#if verdict === 'deep'}
      <p class="said">{m.editor_transclusion_deep()}</p>
    {:else if shown === 'missing'}
      <p class="said">{m.editor_transclusion_heading_missing()}</p>
    {:else}
      <BodyView
        doc={shown}
        {resolveUser}
        {files}
        {references}
        {boardViews}
        transclusions={host}
        class="text-base"
      >
        {#snippet empty()}
          <p class="said">{m.editor_transclusion_empty()}</p>
        {/snippet}
        {#snippet invalid()}
          <p class="said">{m.editor_transclusion_unseen()}</p>
        {/snippet}
      </BodyView>
    {/if}
  {/if}
</section>

<style>
  .transclusion {
    margin-block: 0.25rem;
    border: 1px solid var(--border);
    border-inline-start: 3px solid var(--ring);
    border-radius: var(--radius-lg);
    padding: 0.5rem 1rem 0.75rem;
    background: var(--background);
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    margin-block-end: 0.5rem;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .title {
    min-width: 0;
    flex: 1 1 auto;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    color: var(--foreground);
  }
  .badge {
    max-width: 16rem;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border-radius: 9999px;
    background: var(--muted);
    padding: 0.125rem 0.5rem;
    font-size: 0.75rem;
  }
  .open {
    display: inline-flex;
    align-items: center;
    min-height: 2rem;
    border-radius: var(--radius-md);
    padding: 0 0.5rem;
    color: var(--foreground);
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .open:hover {
    background: var(--muted);
  }
  .open:focus-visible,
  .retry:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .said {
    margin: 0;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .retry {
    margin-inline-start: 0.5rem;
    min-height: 2rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    padding: 0 0.5rem;
    color: var(--foreground);
  }
  @media (pointer: coarse) {
    .open,
    .retry {
      min-height: 2.75rem;
    }
  }
</style>
