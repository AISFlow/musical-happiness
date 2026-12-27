<!--
  How a page of a wiki begins, read for the reader while it is on screen
  (transcluded.svelte.ts), and again as the page changes.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { previewText } from '$lib/editor/transclusion-parts.ts';
  import { acquireTranscluded } from '$lib/state/transcluded.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    /** A page the reader sees (its reference names a page). */
    pageId: string;
  }

  let { workspace, pageId }: Props = $props();

  // svelte-ignore state_referenced_locally (made anew for each page)
  const lease = acquireTranscluded(workspace, pageId);
  const read = $derived(lease.read.state);
  const text = $derived(
    read.status === 'shown'
      ? previewText(read.body, undefined, (id) => workspace.userName(id) ?? '@')
      : '',
  );

  onMount(() => {
    void lease.ensure();
    return () => {
      lease.release();
    };
  });
</script>

{#if text}<p class="text-muted-foreground">{text}</p>{/if}

<style>
  p {
    min-height: 0;
    overflow: hidden;
    white-space: pre-line;
    overflow-wrap: anywhere;
    font-size: 13px;
    line-height: 18px;
  }
</style>
