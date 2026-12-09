<!--
  A body with what reviews it (InlineReviewHost.svelte, fetched apart:
  inline-review-bridge.svelte.ts) where something does (`host`): the bar of
  the review under the body, which it does not push down, and the rail of its
  comments and suggestions docked beside it on a wide page or over it
  elsewhere, when the body is made inert. Elsewhere the body alone.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import {
    inlineReviewChunk,
    type InlineReviewBridge,
    type ReviewHostProps,
  } from './inline-review-bridge.svelte.ts';

  interface Props {
    review: InlineReviewBridge;
    host: ReviewHostProps | undefined;
    children: Snippet;
  }

  let { review, host, children }: Props = $props();
</script>

<div
  class={review.layout.docked ? 'grid items-start gap-5' : 'flex flex-col gap-3'}
  style:grid-template-columns={review.layout.docked ? 'minmax(0, 1fr) 19rem' : undefined}
>
  <div
    class="min-w-0"
    style:grid-column={review.layout.docked ? '1' : undefined}
    style:grid-row={review.layout.docked ? '1' : undefined}
    inert={review.layout.overlayOpen || undefined}
  >
    {@render children()}
  </div>
  {#if host && inlineReviewChunk.value}
    {@const InlineReviewHost = inlineReviewChunk.value}
    <InlineReviewHost {...host} bridge={review} />
  {/if}
</div>
