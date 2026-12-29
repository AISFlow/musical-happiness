<!-- The tags or the references a journal's timeline is narrowed by, each with how many entries have it. -->
<script lang="ts">
  import LinkIcon from '@lucide/svelte/icons/link';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Facet, Named } from '$lib/logic/journal-index.ts';

  interface Props {
    kind: 'tag' | 'reference';
    label: string;
    facets: readonly Facet[];
    picked: readonly Named[];
    /** How many are shown before the reader asks for all; a picked one always is. */
    most: number;
    onToggle: (one: Named) => void;
  }

  let { kind, label, facets, picked, most, onToggle }: Props = $props();

  let isAll = $state(false);
  const held = $derived(new Set(picked.map(({ key }) => key)));
  const shown = $derived(
    isAll ? facets : facets.filter(({ key }, index) => index < most || held.has(key)),
  );
</script>

{#if facets.length > 0}
  <div
    class="flex flex-wrap gap-1"
    role="group"
    aria-label={label}
    data-testid="journal-{kind}-filters"
  >
    {#each shown as facet (facet.key)}
      <button
        type="button"
        data-testid="journal-{kind}-filter"
        data-tag={kind === 'tag' ? facet.key : undefined}
        aria-pressed={held.has(facet.key)}
        class={[
          'inline-flex min-h-7 max-w-full min-w-0 items-center gap-1 rounded-full border px-2.5 py-0.5 text-xs transition-colors roomy:min-h-touch',
          held.has(facet.key)
            ? 'border-primary bg-primary/10 font-medium text-primary'
            : 'text-muted-foreground hover:bg-muted',
        ]}
        onclick={() => {
          onToggle(facet);
        }}
      >
        {#if kind === 'reference'}
          <LinkIcon class="size-3 shrink-0" aria-hidden="true" />
        {/if}
        <span class="min-w-0 truncate">{kind === 'tag' ? '#' : ''}{facet.label}</span>
        <span class="opacity-70">{facet.count}</span>
      </button>
    {/each}
    {#if facets.length > most}
      <button
        type="button"
        aria-expanded={isAll}
        class="inline-flex min-h-7 items-center rounded-full px-2.5 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted roomy:min-h-touch"
        onclick={() => {
          isAll = !isAll;
        }}
      >
        {isAll ? m.journal_filter_fewer() : m.journal_filter_all()}
      </button>
    {/if}
  </div>
{/if}
