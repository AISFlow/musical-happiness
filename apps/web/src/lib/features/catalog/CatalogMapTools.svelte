<!--
  What narrows and gathers the places of the taste map, over their list: each
  place as a pin or near ones as clusters, where there are enough of them, and
  the regions most of them are in, one press each. The map and the list follow
  alike, so all of it works where no map can be shown.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CatalogTally } from '$lib/state/catalog-types.ts';

  interface Props {
    /** Whether there are places enough to gather. */
    canCluster: boolean;
    clustered: boolean;
    /** The regions to choose from; none where they would tell nothing apart. */
    regions: readonly CatalogTally[];
    /** The one chosen; empty for all places. */
    region: string;
    onRegion: (region: string) => void;
  }

  let { canCluster, clustered = $bindable(), regions, region, onRegion }: Props = $props();

  const MODES = [
    { id: 'pins', isOn: false, label: () => m.catalog_map_pins() },
    { id: 'clusters', isOn: true, label: () => m.catalog_map_clusters() },
  ] as const;
</script>

{#if canCluster}
  <div class="modes" role="group" aria-label={m.catalog_map_mode()}>
    {#each MODES as mode (mode.id)}
      <button
        type="button"
        aria-pressed={clustered === mode.isOn}
        data-testid={`catalog-map-mode-${mode.id}`}
        onclick={() => (clustered = mode.isOn)}
      >
        {mode.label()}
      </button>
    {/each}
  </div>
{/if}
{#if regions.length > 0}
  <div
    class="regions"
    role="group"
    aria-label={m.catalog_map_regions()}
    data-testid="catalog-map-regions"
  >
    <button
      type="button"
      aria-pressed={region === ''}
      data-testid="catalog-map-all-places"
      onclick={() => {
        onRegion('');
      }}
    >
      {m.catalog_map_all_places()}
    </button>
    {#each regions as { name, count } (name)}
      <button
        type="button"
        aria-pressed={region === name}
        data-testid="catalog-map-region"
        onclick={() => {
          onRegion(region === name ? '' : name);
        }}
      >
        <span class="name">{name}</span>
        <span class="count">{count}</span>
      </button>
    {/each}
  </div>
{/if}

<style>
  .modes {
    display: flex;
    flex: none;
    padding: 0.125rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
  }
  .regions {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    gap: 0.375rem;
    /* Room for the ring of a focused chip, which the scrolling side would cut. */
    padding: 3px;
  }
  button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.375rem;
    max-width: 100%;
    min-height: 2rem;
    padding: 0 0.625rem;
    border: 0;
    background: none;
    color: var(--muted-foreground);
    font-size: 0.875rem;
    cursor: pointer;
  }
  .modes button {
    flex: 1;
    border-radius: var(--radius-md);
    font-weight: 500;
  }
  .regions button {
    border: 1px solid var(--border);
    border-radius: 999px;
  }
  button:hover,
  button[aria-pressed='true'] {
    background: var(--accent);
    color: var(--foreground);
  }
  .regions button[aria-pressed='true'] {
    border-color: var(--primary);
  }
  button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .name {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .count {
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }
  /* Comfortable density / coarse pointer touch targets (`>= 44px`). */
  :global([data-density='comfortable']) button {
    min-height: 2.75rem;
  }
  @media (pointer: coarse) {
    :global(html:not([data-density])) button {
      min-height: 2.75rem;
    }
  }
</style>
