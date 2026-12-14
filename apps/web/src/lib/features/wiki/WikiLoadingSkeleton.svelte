<!--
  Layout-shift-free loading skeleton and calm retry error view for WikiPage and
  WikiScreen: mirrors the left tree rail, 48rem reading column, and wide-monitor
  outline rail without shifting content when the wiki finishes loading.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  import './wiki-wide.css';

  let { tree = true, onRetry }: { tree?: boolean; onRetry?: (() => void) | undefined } = $props();
</script>

{#if onRetry}
  <div class="grid h-full place-items-center p-6 text-center" data-testid="wiki-load-error">
    <div class="grid max-w-sm justify-items-center gap-3">
      <p class="text-sm text-muted-foreground" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={onRetry}>
        {m.app_retry()}
      </Button>
    </div>
  </div>
{:else}
  <div class="wiki-skeleton-shell" role="status" data-testid="wiki-loading-skeleton">
    <span class="sr-only">{m.app_loading()}</span>
    {#if tree}
      <div class="wiki-skeleton-tree" aria-hidden="true">
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w72 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w85 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w60 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w85 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w72 animate-pulse"></div>
      </div>
    {/if}
    <div class="wiki-skeleton-main" aria-hidden="true">
      <div class="wiki-skeleton-doc">
        <div class="wiki-skeleton-bar-meta animate-pulse"></div>
        <div class="wiki-skeleton-bar-title animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w92 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w85 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w72 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w92 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w60 animate-pulse"></div>
      </div>
      <div class="wiki-skeleton-rail">
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w60 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w85 animate-pulse"></div>
        <div class="wiki-skeleton-bar wiki-skeleton-bar-w72 animate-pulse"></div>
      </div>
    </div>
  </div>
{/if}
