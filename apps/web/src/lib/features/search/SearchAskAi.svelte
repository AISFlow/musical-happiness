<!-- Hands what is typed on to the assistant of the workspace, by its button or its keys (⌘J). -->
<script lang="ts">
  import SparklesIcon from '@lucide/svelte/icons/sparkles';

  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    query: string;
    keys: string;
    onAsk: (query: string) => void;
  }

  let { query, keys, onAsk }: Props = $props();
</script>

<div class="border-t pt-2">
  <button
    type="button"
    data-testid="search-ask-ai"
    class="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-2 text-left text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none roomy:min-h-touch"
    onclick={() => {
      onAsk(query);
    }}
  >
    <span class="flex min-w-0 items-center gap-2">
      <SparklesIcon class="size-4 shrink-0 text-primary" aria-hidden="true" />
      <span class="truncate">
        {query ? m.ai_qa_palette_action_query({ query }) : m.ai_qa_palette_action()}
      </span>
    </span>
    {#if keys}
      <kbd class="shrink-0 rounded border px-1.5 py-0.5 font-mono text-xs">{keys}</kbd>
    {/if}
  </button>
</div>
