<!-- Where the search looks: everywhere, or in one of the places. One is chosen, as of radio buttons. -->
<script lang="ts">
  import { arrowChoice } from '$lib/components/arrow-choice.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { SearchChip } from './search-session.svelte.ts';

  interface Props {
    chip: SearchChip;
    /** The entries of diaries are a kind to find: in the reader's own space alone. */
    withEntries: boolean;
    onChoose: (chip: SearchChip) => void;
  }

  let { chip, withEntries, onChoose }: Props = $props();

  const CHIPS = $derived<{ chip: SearchChip; label: () => string }[]>([
    { chip: 'all', label: m.search_kind_all },
    { chip: 'boards', label: m.search_scope_boards },
    { chip: 'wikis', label: m.search_scope_wikis },
    { chip: 'journals', label: m.search_kind_journal_entries },
    { chip: 'units', label: m.search_kind_units },
    ...(withEntries ? [{ chip: 'entries' as const, label: m.search_kind_entries }] : []),
    { chip: 'papers', label: m.search_scope_papers },
    { chip: 'files', label: m.search_scope_files },
  ]);
</script>

<div
  role="radiogroup"
  aria-label={m.search_kinds()}
  class="flex flex-wrap gap-1"
  data-testid="search-kinds"
  {@attach arrowChoice()}
>
  {#each CHIPS as each (each.chip)}
    <button
      type="button"
      role="radio"
      aria-checked={chip === each.chip}
      data-chip={each.chip}
      class="rounded-full border px-3 py-1 text-xs aria-checked:border-primary aria-checked:bg-primary aria-checked:text-primary-foreground roomy:min-h-touch"
      onclick={() => {
        onChoose(each.chip);
      }}
    >
      {each.label()}
    </button>
  {/each}
</div>
