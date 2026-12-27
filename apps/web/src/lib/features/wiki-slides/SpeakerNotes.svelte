<!--
  What the speaker wrote for themselves on the slide shown: beside it, or
  below it where there is little width. It takes the focus, so that the keys
  scroll it where it is longer than its room (SlideShow.svelte leaves them).
-->
<script lang="ts">
  import BodyView from '$lib/editor/BodyView.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BodyNode } from '$lib/logic/body-nodes.ts';

  import type { SlideDrawing } from './slide-drawing.ts';

  interface Props {
    notes: BodyNode | null | undefined;
    drawing: SlideDrawing;
  }

  let { notes, drawing }: Props = $props();

  let panel: HTMLElement | undefined;
  // The next notes are read from their beginning. The panel stays, and the focus in it.
  $effect(() => {
    if (panel && notes !== undefined) panel.scrollTop = 0;
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<aside
  bind:this={panel}
  class="notes"
  aria-label={m.wiki_slides_notes()}
  tabindex="0"
  data-testid="wiki-slides-notes"
>
  <h2>{m.wiki_slides_notes()}</h2>
  {#if notes}
    <BodyView doc={notes} zoomImages={false} {...drawing}>
      {#snippet invalid()}<p role="alert">{m.wiki_slides_invalid()}</p>{/snippet}
    </BodyView>
  {:else}
    <p class="none">{m.wiki_slides_notes_empty()}</p>
  {/if}
</aside>

<style>
  .notes {
    display: flex;
    width: clamp(18rem, 24vw, 32rem);
    flex: none;
    flex-direction: column;
    gap: 0.75rem;
    overflow-y: auto;
    border-inline-start: 1px solid var(--border);
    padding: 1rem 1.25rem;
  }
  .notes:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  h2 {
    font-size: 0.875rem;
    font-weight: 600;
    color: var(--muted-foreground);
  }
  .none {
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  @media (width < 48rem) {
    .notes {
      width: auto;
      max-height: 38%;
      border-block-start: 1px solid var(--border);
      border-inline-start: 0;
    }
  }
</style>
