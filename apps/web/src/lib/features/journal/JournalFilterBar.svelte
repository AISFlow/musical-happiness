<!--
  Narrows a journal's timeline: a search in titles and the start of each text, sealed entries
  only, and the tags and references the entries have. What is picked is the view's, so it
  stays while the drawer is closed.
-->
<script lang="ts">
  import ShieldCheckIcon from '@lucide/svelte/icons/shield-check';
  import XIcon from '@lucide/svelte/icons/x';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Named } from '$lib/logic/journal-index.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { JournalView } from './journal-view.svelte.ts';
  import JournalFacets from './JournalFacets.svelte';

  let { view }: { view: JournalView } = $props();
</script>

<div class="grid grid-cols-1 gap-2" role="search" aria-label={m.journal_filter_label()}>
  <div class="flex items-center gap-1.5">
    <input
      type="search"
      bind:value={view.query}
      placeholder={m.journal_filter_search()}
      aria-label={m.journal_filter_search()}
      data-testid="journal-filter-search"
      class="min-h-8 min-w-0 flex-1 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch"
    />
    <Button
      variant={view.sealed ? 'secondary' : 'ghost'}
      size="sm"
      class="h-8 shrink-0 px-2 text-xs roomy:min-h-touch"
      aria-pressed={view.sealed}
      data-testid="journal-filter-sealed"
      onclick={() => {
        view.sealed = !view.sealed;
      }}
    >
      <ShieldCheckIcon class="size-3.5" aria-hidden="true" />
      {m.journal_filter_sealed()}
    </Button>
  </div>

  <div class="journal-facets grid grid-cols-1 gap-2">
    <JournalFacets
      kind="tag"
      label={m.journal_entry_tags()}
      facets={view.tagFacets}
      picked={view.filter.tags}
      most={8}
      onToggle={(tag: Named) => {
        view.toggleTag(tag);
      }}
    />
    <JournalFacets
      kind="reference"
      label={m.journal_filter_references()}
      facets={view.referenceFacets}
      picked={view.filter.references}
      most={4}
      onToggle={(reference: Named) => {
        view.toggleReference(reference);
      }}
    />
  </div>

  {#if view.failed}
    <div class="flex items-center justify-between gap-2 text-xs" role="alert">
      <span class="min-w-0">
        {view.journal.entriesStatus === 'failed'
          ? m.journal_filter_entries_failed()
          : m.journal_filter_reading_failed()}
      </span>
      <Button
        variant="outline"
        size="sm"
        class="h-8 shrink-0 px-2 text-xs roomy:min-h-touch"
        onclick={() => {
          view.retry();
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {/if}

  <div class="flex items-center justify-between gap-2">
    <p
      class="min-w-0 text-xs text-muted-foreground"
      role="status"
      data-testid="journal-filter-count"
    >
      {#if view.active > 0}
        {m.journal_filter_active({
          filters: view.active,
          shown: view.shown.length,
          loaded: view.journal.entries.length,
        })}
      {/if}
      {#if view.bodies.reading}
        {m.journal_filter_reading()}
      {:else if view.active > 0 && view.journal.hasMore}
        {m.journal_filter_partial()}
      {/if}
    </p>
    {#if view.active > 0}
      <Button
        variant="ghost"
        size="sm"
        class="h-8 shrink-0 px-2 text-xs roomy:min-h-touch"
        data-testid="journal-clear-filters"
        onclick={() => {
          view.clear();
        }}
      >
        <XIcon class="size-3.5" aria-hidden="true" />
        {m.journal_filter_clear()}
      </Button>
    {/if}
  </div>
</div>
