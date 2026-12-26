<!-- A name with what was looked for in it marked, each piece drawn as text. -->
<script lang="ts">
  import { matchParts } from '$lib/logic/wiki-text-match.ts';

  let { text, query }: { text: string; query: string } = $props();
</script>

{#each matchParts(text, query) as part (part.at)}{#if part.matched}<mark>
      {part.text}
    </mark>{:else}{part.text}{/if}{/each}

<style>
  mark {
    border-radius: var(--radius-sm);
    background: color-mix(in oklch, var(--primary) 18%, transparent);
    color: inherit;
  }
</style>
