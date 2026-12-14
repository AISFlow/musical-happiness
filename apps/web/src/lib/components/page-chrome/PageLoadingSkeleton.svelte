<!--
  Subtle, layout-shift-free page loading skeleton.

  Follows UI Pattern Atlas v1.3.0 (`skeleton`, `optimistic-ui-skeleton`,
  `spinner-skeleton`, Doherty Threshold): keeps deterministic placeholder geometry
  so loaded content arrives without layout jumps, hides decorative blocks with
  `aria-hidden="true"`, announces one polite `role="status"` message for screen
  readers, and pauses animation under `prefers-reduced-motion`.
-->
<script lang="ts">
  import type { ClassValue } from 'svelte/elements';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Skeleton } from '$lib/ui/skeleton/index.js';

  interface Props {
    /** Screen-reader status text announced once while loading. */
    label?: string;
    /** Predictable geometry matching the target screen (`list`, `cards`, or `detail`). */
    layout?: 'list' | 'cards' | 'detail';
    /** Number of repeated placeholder rows/cards (`1..8`). */
    rows?: number;
    /** Constrain inner layout to `--container-wide` (`90rem` / `1440px`). */
    wide?: boolean;
    testId?: string;
    class?: ClassValue;
  }

  let {
    label,
    layout = 'list',
    rows = 4,
    wide = false,
    testId,
    class: className,
  }: Props = $props();

  const count = $derived(Math.max(1, Math.min(8, Math.round(rows))));
  const items = $derived(Array.from({ length: count }, (_, index) => index + 1));
  const statusText = $derived(label ?? m.app_loading());
</script>

<div
  data-slot="page-loading-skeleton"
  data-layout={layout}
  data-testid={testId}
  class={['w-full p-6', wide && 'mx-auto max-w-wide', className]}
>
  <p class="sr-only" role="status">{statusText}</p>
  <div aria-busy="true">
    <div aria-hidden="true" class="flex flex-col gap-4">
      <div class="flex items-center justify-between gap-4 border-b border-border pb-3">
        <Skeleton class="h-6 w-48" />
        <Skeleton class="h-8 w-24" />
      </div>

      {#if layout === 'cards'}
        <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {#each items as item (item)}
            <div class="flex flex-col gap-2.5 rounded-lg border border-border bg-card p-4">
              <Skeleton class="h-5 w-2/3" />
              <Skeleton class="h-4 w-full" />
              <Skeleton class="h-4 w-1/2" />
            </div>
          {/each}
        </div>
      {:else if layout === 'detail'}
        <div class="mx-auto flex w-full max-w-3xl flex-col gap-3">
          <Skeleton class="h-6 w-2/3" />
          <Skeleton class="h-4 w-1/3" />
          <div class="mt-2 flex flex-col gap-2">
            {#each items as item (item)}
              <Skeleton class={item % 2 === 0 ? 'h-4 w-2/3' : 'h-4 w-full'} />
            {/each}
          </div>
        </div>
      {:else}
        <div class="flex flex-col rounded-lg border border-border bg-card">
          {#each items as item (item)}
            <div
              class="flex items-center justify-between gap-3 border-b border-border px-4 py-3 last:border-b-0"
            >
              <div class="flex min-w-0 flex-1 flex-col gap-1.5">
                <Skeleton class={item % 2 === 0 ? 'h-4 w-2/3' : 'h-4 w-1/2'} />
                <Skeleton class="h-3 w-32 max-w-full" />
              </div>
              <Skeleton class="h-5 w-16 shrink-0" />
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
</div>
