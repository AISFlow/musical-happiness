<!--
  Layout-shift-free loading skeleton for `/admin`: mirrors the header, scope
  notice, sticky left section rail, KPI counters, and dual action panels across
  390px to 2560px viewports.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import './operator-admin.css';

  let { fullPage = false }: { fullPage?: boolean } = $props();
</script>

{#snippet body()}
  <div class="operator-skeleton-shell" aria-hidden="true">
    <div class="operator-skeleton-rail">
      {#each [1, 2, 3, 4, 5, 6] as item (item)}
        <div class="operator-skeleton-rail-item animate-pulse"></div>
      {/each}
    </div>
    <div class="grid min-w-0 gap-5">
      <div class="operator-skeleton-kpis">
        {#each [1, 2, 3, 4] as kpi (kpi)}
          <div class="operator-skeleton-card">
            <div class="operator-skeleton-bar operator-skeleton-w65 animate-pulse"></div>
            <div class="operator-skeleton-num animate-pulse"></div>
          </div>
        {/each}
      </div>
      <div class="operator-skeleton-cards">
        {#each [1, 2] as panel (panel)}
          <div class="operator-skeleton-card">
            <div class="operator-skeleton-bar operator-skeleton-w45 animate-pulse"></div>
            <div class="operator-skeleton-bar operator-skeleton-w85 animate-pulse"></div>
            <div class="operator-skeleton-bar operator-skeleton-w65 animate-pulse"></div>
          </div>
        {/each}
      </div>
    </div>
  </div>
{/snippet}

{#if fullPage}
  <main
    class="operator-page flex min-h-[calc(100dvh-var(--safe-top))] flex-col gap-5 px-4 pt-6 pb-[calc(1.5rem+var(--safe-bottom))] sm:px-6"
    data-testid="operator-loading"
  >
    <span class="sr-only" role="status">{m.operator_loading()}</span>
    <div class="grid gap-2" aria-hidden="true">
      <div class="operator-skeleton-num operator-skeleton-w45 animate-pulse"></div>
      <div class="operator-skeleton-bar operator-skeleton-w65 animate-pulse"></div>
    </div>
    <div class="operator-skeleton-card" aria-hidden="true">
      <div class="operator-skeleton-bar operator-skeleton-w85 animate-pulse"></div>
    </div>
    {@render body()}
  </main>
{:else}
  <div role="status" data-testid="operator-loading">
    <span class="sr-only">{m.operator_loading()}</span>
    {@render body()}
  </div>
{/if}
