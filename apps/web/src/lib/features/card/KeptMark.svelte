<!--
  What was written in a card or a day's entry that the server did not read,
  kept and not saved yet (`KeptSaves`): a small mark there, with "Save again",
  while it is kept, whether or not the shell's line was dismissed.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { KeptSaves } from '$lib/state/kept-saves.svelte.ts';

  interface Props {
    keptSaves: KeptSaves;
    /** The key the writer keeps it under: a card's identifier, `diary:` and an entry's. */
    keptKey: string | undefined;
  }

  let { keptSaves, keptKey }: Props = $props();

  const kept = $derived(keptKey !== undefined && keptSaves.keys.has(keptKey));
</script>

{#if kept}
  <span class="inline-flex shrink-0 items-center gap-1 text-xs" data-testid="kept-mark">
    <span class="text-destructive">{m.app_kept_not_saved_yet()}</span>
    <button
      type="button"
      class="rounded-md px-1 font-medium hover:bg-muted roomy:min-h-touch"
      onclick={() => void keptSaves.saveAgain(keptKey)}
    >
      {m.app_problem_save_again()}
    </button>
  </span>
{/if}
