<!--
  Layout-shift-free loading skeleton and calm retry error view for JournalPage
  and JournalScreen: mirrors the timeline rail and 48rem-52rem entry reader.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { paneWidths } from '$lib/layout/pane-widths.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import './journal-wide.css';

  let { rail = true, onRetry }: { rail?: boolean; onRetry?: (() => void) | undefined } = $props();
</script>

{#if onRetry}
  <div class="grid h-full place-items-center p-6 text-center" data-testid="journal-load-error">
    <div class="grid max-w-sm justify-items-center gap-3">
      <p class="text-sm text-muted-foreground" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={onRetry}>
        {m.app_retry()}
      </Button>
    </div>
  </div>
{:else}
  <div
    class="journal-skeleton-shell"
    role="status"
    data-testid="journal-loading-skeleton"
    data-wide={paneWidths.wideContent ? 'true' : undefined}
  >
    <span class="sr-only">{m.app_loading()}</span>
    {#if rail}
      <div class="journal-skeleton-rail" aria-hidden="true">
        <div class="journal-skeleton-cta animate-pulse"></div>
        <div class="journal-skeleton-bar journal-skeleton-w78 animate-pulse"></div>
        {#each [1, 2, 3, 4] as item (item)}
          <div class="journal-skeleton-entry">
            <div class="journal-skeleton-bar journal-skeleton-w90 animate-pulse"></div>
            <div class="journal-skeleton-bar journal-skeleton-w65 animate-pulse"></div>
          </div>
        {/each}
      </div>
    {/if}
    <div class="journal-skeleton-doc" aria-hidden="true">
      <div class="journal-skeleton-meta animate-pulse"></div>
      <div class="journal-skeleton-title animate-pulse"></div>
      <div class="journal-skeleton-bar journal-skeleton-w90 animate-pulse"></div>
      <div class="journal-skeleton-bar journal-skeleton-w78 animate-pulse"></div>
      <div class="journal-skeleton-bar journal-skeleton-w90 animate-pulse"></div>
      <div class="journal-skeleton-bar journal-skeleton-w65 animate-pulse"></div>
    </div>
  </div>
{/if}
