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

  interface FooterHost {
    readonly active: boolean;
    mount(controls: Snippet): () => void;
  }

  interface Props {
    review: InlineReviewBridge;
    host: ReviewHostProps | undefined;
    children: Snippet<[footerHost: FooterHost]>;
  }

  let { review, host, children }: Props = $props();

  let footerControls = $state.raw<Snippet | undefined>(undefined);
  const reviewMounted = $derived(Boolean(host && inlineReviewChunk.value));

  const footerHost: FooterHost = {
    get active() {
      return reviewMounted;
    },
    mount(controls: Snippet) {
      footerControls = controls;
      return () => {
        if (footerControls === controls) footerControls = undefined;
      };
    },
  };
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
    {@render children(footerHost)}
  </div>
  {#if host && inlineReviewChunk.value}
    {@const InlineReviewHost = inlineReviewChunk.value}
    <InlineReviewHost {...host} bridge={review} {footerControls} />
  {/if}
</div>
