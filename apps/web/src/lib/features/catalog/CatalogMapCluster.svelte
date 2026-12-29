<!--
  The places near each other that one pin of the taste map stands for: how
  many, how they are rated, the best of them, and each to be chosen.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { PlaceCluster, PlacedEntry } from './catalog-map-clusters.ts';
  import { starsNumber, starsText } from './catalog.ts';

  interface Props {
    cluster: PlaceCluster;
    /** What the area is called. */
    name: string;
    placeOf: (entry: PlacedEntry) => string;
    onChoose: (entry: PlacedEntry) => void;
  }

  let { cluster, name, placeOf, onChoose }: Props = $props();
</script>

<section class="cluster" data-testid="catalog-map-cluster-panel" aria-label={name}>
  <h2>{name}</h2>
  <p class="figures">
    {m.catalog_map_count({ count: cluster.count })}
    {#if cluster.averageRatingHalf !== null}
      · {m.catalog_map_average({ stars: starsNumber(cluster.averageRatingHalf) })}
    {/if}
  </p>
  {#if cluster.averageRatingHalf !== null}
    <p class="best">{m.catalog_map_best({ title: cluster.topTitle })}</p>
  {/if}
  <ul>
    {#each cluster.entries as entry (entry.id)}
      <li>
        <button
          type="button"
          data-testid="catalog-map-cluster-entry"
          onclick={() => {
            onChoose(entry);
          }}
        >
          <span class="title">{entry.title}</span>
          {#if entry.ratingHalf !== null}
            <span
              class="stars"
              role="img"
              aria-label={m.catalog_rating_label({ stars: starsNumber(entry.ratingHalf) })}
            >
              {starsText(entry.ratingHalf)}
            </span>
          {/if}
          <span class="where">{placeOf(entry)}</span>
        </button>
      </li>
    {/each}
  </ul>
</section>

<style>
  .cluster {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    padding: 0.875rem;
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    background: var(--card);
  }
  h2,
  p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  h2 {
    font-size: 1rem;
    font-weight: 600;
  }
  .figures,
  .stars,
  .where {
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .best {
    font-size: 0.875rem;
  }
  ul {
    margin: 0.25rem 0 0;
    padding: 0;
    list-style: none;
  }
  button {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 0.5rem;
    align-items: baseline;
    width: 100%;
    min-height: 2.75rem;
    padding: 0.375rem 0.5rem;
    border: 0;
    border-radius: var(--radius-md);
    background: none;
    color: var(--foreground);
    font-size: 0.875rem;
    text-align: start;
    cursor: pointer;
  }
  button:hover {
    background: var(--accent);
  }
  button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .title,
  .where {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .where {
    grid-column: 1 / -1;
  }
</style>
