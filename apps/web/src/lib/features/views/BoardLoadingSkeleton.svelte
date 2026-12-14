<!--
  Layout-shift-free loading skeleton for BoardPage: reserves the exact 3rem
  ViewHeader height and responsive column placeholders across 390px to 2560px
  viewports while announcing loading cleanly via `role="status"`.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import './board-skeleton.css';

  const COLUMNS = [
    { key: 'c1', tier: '', cards: 3 },
    { key: 'c2', tier: 'board-skeleton-col-extra board-skeleton-col-md', cards: 2 },
    { key: 'c3', tier: 'board-skeleton-col-extra board-skeleton-col-lg', cards: 3 },
    { key: 'c4', tier: 'board-skeleton-col-extra board-skeleton-col-xl', cards: 2 },
  ] as const;
</script>

<div class="board-skeleton" role="status" data-testid="board-loading-skeleton">
  <span class="sr-only">{m.app_loading()}</span>
  <div class="board-skeleton-header" aria-hidden="true">
    <div class="board-skeleton-pill animate-pulse"></div>
    <div class="board-skeleton-tools">
      <div class="board-skeleton-icon animate-pulse"></div>
      <div class="board-skeleton-icon animate-pulse"></div>
      <div class="board-skeleton-cta animate-pulse"></div>
    </div>
  </div>
  <div class="board-skeleton-columns" aria-hidden="true">
    {#each COLUMNS as col (col.key)}
      <div class={['board-skeleton-col', col.tier]}>
        <div class="board-skeleton-col-head">
          <div class="board-skeleton-col-title animate-pulse"></div>
          <div class="board-skeleton-col-count animate-pulse"></div>
        </div>
        {#each { length: col.cards } as _, idx (idx)}
          <div class="board-skeleton-card">
            <div class="board-skeleton-line animate-pulse"></div>
            <div class="board-skeleton-line-short animate-pulse"></div>
          </div>
        {/each}
      </div>
    {/each}
  </div>
</div>
