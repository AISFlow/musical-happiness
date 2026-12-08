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
-->
<script lang="ts">
  import { onMount, untrack } from 'svelte';

  import BodyView from '$lib/editor/BodyView.svelte';
  import type { DocNode } from '$lib/editor/schema.ts';
  import { sectionOf, type TransclusionVerdict } from '$lib/editor/transclusion-parts.ts';
  import type { MountTransclusion, TranscludedTarget } from '$lib/editor/transclusion-read.ts';
  import { bodyReferences } from '$lib/features/card/body-references.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import { asksBeside, splitOpener } from '$lib/state/split-pane.svelte.ts';
  import { Transcluded } from '$lib/state/transcluded.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    target: TranscludedTarget;
    verdict: TransclusionVerdict;
    /** Draws the transclusions of what is shown, one body further in. */
    nested: MountTransclusion;
  }

  let { workspace, target, verdict, nested }: Props = $props();

  const read = untrack(() => new Transcluded(workspace, target.id));
  const titles = $derived(referenceTitles(workspace));

  // Read once drawn (a cycle reads nothing), and no more once gone: `read` follows its changes.
  onMount(() => {
    if (untrack(() => verdict) !== 'cycle') void read.read();
    return () => {
      read.stop();
    };
  });

  const state = $derived(read.state);
  /** What it names, as the workspace knows it now: a title changed elsewhere shows. */
  const linked = $derived(
    state.status === 'shown' ? (titles.of(target.id) ?? state.block) : undefined,
  );
  const title = $derived(linked ? linked.title || m.editor_reference_untitled() : '');
  const href = $derived(linked ? titles.places?.href(linked) : undefined);

  /** The document shown: the whole body, the part below the heading, or `missing` for a heading it has not. */
  const shown = $derived.by((): DocNode | null | 'missing' => {
    if (state.status !== 'shown') return null;
    if (target.heading === undefined) return state.body;
    const part = sectionOf(state.body, target.heading);
    return part ? { type: 'doc', content: part } : 'missing';
  });

  const references = $derived(bodyReferences({ workspace }, target.id));
  const host = $derived({ mount: nested });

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
  data-transclusion-state={verdict === 'cycle' ? 'cycle' : state.status}
  aria-label={linked ? m.editor_transclusion_label({ title }) : undefined}
>
  {#if verdict === 'cycle'}
    <p class="said">{m.editor_transclusion_cycle()}</p>
  {:else if state.status === 'loading'}
    <p class="said" role="status">{m.app_loading()}</p>
  {:else if state.status === 'unseen'}
    <p class="said" data-transclusion-state="unseen">{m.editor_transclusion_unseen()}</p>
  {:else if state.status === 'failed'}
    <p class="said" role="alert">
      {m.app_problem_load()}
      <button type="button" class="retry" onclick={() => void read.read()}>{m.app_retry()}</button>
    </p>
  {:else}
    <header class="bar">
      <span class="title">
        {#if linked?.icon}<span aria-hidden="true">{linked.icon}</span>{/if}
        {title}
      </span>
      {#if target.heading !== undefined}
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
        {references}
        boardViews={embeddedBoards(workspace).host}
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
