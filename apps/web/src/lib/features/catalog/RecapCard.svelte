<!--
  The recap of a year (or of all time) of the catalog chosen, or of every
  catalog: how many entries, the mean rating, how many are on the map and have a
  photo, the best rated, the places most gone to, and a bar for each month and
  each rating. A bar of a rating narrows the entries to that rating and up, and
  a region to those the search finds it in; pressed again, neither does. While
  the recap of another catalog or year is on its way, neither is to be pressed:
  they are of the one before. The recap itself can be taken out
  (`RecapExport.svelte`). Folded on a phone until opened.
-->
<script lang="ts">
  import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { page } from '$lib/layout/room.svelte.ts';
  import type { Catalog, CatalogEntry, CatalogRecap } from '$lib/state/catalog-types.ts';

  import type { Loading } from './catalog-hub.svelte.ts';
  import {
    barShares,
    NO_FILTERS,
    recapPlaces,
    starsNumber,
    starsText,
    type CatalogFilters,
  } from './catalog.ts';
  import CatalogCategoryIcon from './CatalogCategoryIcon.svelte';
  import RecapExport from './RecapExport.svelte';

  interface Props {
    recap: CatalogRecap | undefined;
    status: Loading;
    year: number | undefined;
    catalog: Catalog | undefined;
    coverUrl: (entry: CatalogEntry) => string | undefined;
    onOpen: (entry: CatalogEntry) => void;
    /** The filters of the entries, which the ratings and the regions set. */
    filters?: CatalogFilters;
  }

  let {
    recap,
    status,
    year,
    catalog,
    coverUrl,
    onOpen,
    filters = $bindable({ ...NO_FILTERS }),
  }: Props = $props();

  let open = $state(page.stage !== 'compact');
  const uid = $props.id();

  const heading = $derived(
    year === undefined ? m.catalog_recap_all_time() : m.catalog_recap_year({ year: String(year) }),
  );
  const months = $derived(barShares(recap?.monthlyCounts ?? []));
  const ratings = $derived(barShares(recap?.ratingHistogram ?? []));
  const places = $derived(recap ? recapPlaces(recap) : []);
  const searched = $derived(filters.q.trim());
</script>

<section class="recap" data-testid="catalog-recap" aria-labelledby={`${uid}-title`}>
  <header>
    <button
      type="button"
      class="fold"
      aria-expanded={open}
      aria-controls={`${uid}-body`}
      onclick={() => (open = !open)}
    >
      <span id={`${uid}-title`} class="title">
        {#if catalog}
          <CatalogCategoryIcon category={catalog.category} icon={catalog.icon} />
          <span>{catalog.title} · {heading}</span>
        {:else}
          {heading}
        {/if}
      </span>
      <ChevronDownIcon aria-hidden="true" class={open ? 'turned' : ''} />
    </button>
  </header>
  <div id={`${uid}-body`} class="body" hidden={!open}>
    {#if status === 'failed'}
      <p class="quiet" role="alert">{m.app_problem_load()}</p>
    {:else if !recap}
      <p class="quiet" aria-busy="true">{m.catalog_loading()}</p>
    {:else}
      <dl class="figures">
        <div>
          <dt>{m.catalog_recap_total()}</dt>
          <dd data-testid="catalog-recap-total">{recap.totalCount}</dd>
        </div>
        <div>
          <dt>{m.catalog_recap_average()}</dt>
          <dd>{recap.averageRatingHalf === null ? '–' : starsNumber(recap.averageRatingHalf)}</dd>
        </div>
        <div>
          <dt>{m.catalog_recap_placed()}</dt>
          <dd>{recap.placedCount}</dd>
        </div>
        <div>
          <dt>{m.catalog_recap_photos()}</dt>
          <dd>{recap.photoCount}</dd>
        </div>
      </dl>
      <div class="panels">
        <figure>
          <figcaption>{m.catalog_recap_months()}</figcaption>
          <ol class="bars">
            {#each months as share, index (index)}
              <li
                title={m.catalog_recap_month_bar({
                  month: String(index + 1),
                  count: String(recap.monthlyCounts[index] ?? 0),
                })}
              >
                <span class="bar" style:--share={`${String(share)}%`}></span>
                <span class="tick">{index + 1}</span>
              </li>
            {/each}
          </ol>
        </figure>
        <figure>
          <figcaption>{m.catalog_recap_ratings()}</figcaption>
          <ol class="bars ratings">
            {#each ratings as share, index (index)}
              {@const half = index + 1}
              {@const pressed = filters.minRatingHalf === half}
              {@const says = m.catalog_recap_rating_filter({
                stars: starsNumber(half),
                count: String(recap.ratingHistogram[index] ?? 0),
              })}
              <li>
                <button
                  type="button"
                  title={says}
                  aria-label={says}
                  aria-pressed={pressed}
                  disabled={status !== 'ready'}
                  data-testid="catalog-recap-rating"
                  onclick={() => (filters.minRatingHalf = pressed ? 0 : half)}
                >
                  <span class="bar" style:--share={`${String(share)}%`}></span>
                  <span class="tick">{index % 2 === 1 ? String(half / 2) : ''}</span>
                </button>
              </li>
            {/each}
          </ol>
        </figure>
        {#if recap.topEntries.length > 0}
          <div class="best">
            <h3>{m.catalog_recap_best()}</h3>
            <ol>
              {#each recap.topEntries as entry (entry.id)}
                {@const cover = coverUrl(entry)}
                <li>
                  <button
                    type="button"
                    onclick={() => {
                      onOpen(entry);
                    }}
                  >
                    {#if cover}<img src={cover} alt="" loading="lazy" />{/if}
                    <span class="name">{entry.title}</span>
                    {#if entry.ratingHalf !== null}
                      <span class="stars">{starsText(entry.ratingHalf)}</span>
                    {/if}
                  </button>
                </li>
              {/each}
            </ol>
          </div>
        {/if}
        {#if places.length > 0}
          <div class="best">
            <h3>{m.catalog_recap_regions()}</h3>
            <ol class="tally">
              {#each places as place (`${place.kind}:${place.name}`)}
                <li>
                  {#if place.kind === 'region'}
                    {@const pressed = searched === place.name.trim()}
                    <button
                      type="button"
                      title={m.catalog_recap_region_filter({ region: place.name })}
                      aria-pressed={pressed}
                      disabled={status !== 'ready'}
                      data-testid="catalog-recap-region"
                      onclick={() => (filters.q = pressed ? '' : place.name)}
                    >
                      <span class="name">{place.name}</span>
                      <span>{place.count}</span>
                    </button>
                  {:else}
                    <span class="name">{place.name}</span>
                    <span>{place.count}</span>
                  {/if}
                </li>
              {/each}
            </ol>
          </div>
        {/if}
      </div>
      {#if recap.totalCount > 0}
        <RecapExport {recap} title={catalog?.title} disabled={status !== 'ready'} />
      {/if}
    {/if}
  </div>
</section>

<style>
  .recap {
    border: 1px solid var(--border);
    border-radius: calc(var(--radius) * 1.4);
    background: var(--card);
    color: var(--card-foreground);
  }
  .fold {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    width: 100%;
    min-height: 2.75rem;
    padding: 0.5rem 1rem;
    border: 0;
    background: none;
    color: inherit;
    text-align: start;
    cursor: pointer;
  }
  .fold:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  .title {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-width: 0;
    font-weight: 500;
  }
  .fold :global(svg) {
    width: 1rem;
    height: 1rem;
    flex: none;
    transition: transform 150ms;
  }
  .fold :global(svg.turned) {
    transform: rotate(180deg);
  }
  .body {
    padding: 0 1rem 1rem;
  }
  .quiet {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }
  .figures {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 0.5rem;
    margin: 0 0 1rem;
  }
  .figures div {
    padding: 0.625rem 0.75rem;
    border-radius: var(--radius-lg);
    background: var(--muted);
  }
  dt {
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  dd {
    margin: 0;
    font-size: 1.5rem;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .panels {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 14rem), 1fr));
    gap: 1rem;
  }
  figure {
    margin: 0;
  }
  figcaption,
  h3 {
    margin: 0 0 0.5rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-weight: 500;
  }
  .bars {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    align-items: end;
    gap: 0.25rem;
    height: 6rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .bars.ratings {
    grid-template-columns: repeat(10, minmax(0, 1fr));
  }
  .bars:not(.ratings) li,
  .bars button {
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    align-items: center;
    height: 100%;
    gap: 0.25rem;
  }
  .bars.ratings li {
    height: 100%;
  }
  .bars button {
    width: 100%;
    padding: 0;
    border: 0;
    border-radius: var(--radius-md);
    background: none;
    cursor: pointer;
  }
  .bars button:is(:hover, [aria-pressed='true']) {
    background: var(--accent);
  }
  .bars button[aria-pressed='true'] .tick {
    color: var(--foreground);
    font-weight: 700;
  }
  .bars button[aria-pressed='true'],
  .best button[aria-pressed='true'] {
    box-shadow: 0 0 0 1px var(--primary);
  }
  .bar {
    width: 100%;
    height: max(2px, calc(var(--share) * 0.8));
    border-radius: 3px 3px 0 0;
    background: var(--chart-1);
  }
  .ratings .bar {
    background: var(--option-orange);
  }
  .tick {
    /* A bar with no name stands on the line the others do. */
    min-height: 1em;
    color: var(--muted-foreground);
    font-size: 0.625rem;
    line-height: 1;
  }
  .best ol {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .best button {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 100%;
    padding: 0.25rem;
    border: 0;
    border-radius: var(--radius-md);
    background: none;
    color: inherit;
    font-size: 0.875rem;
    text-align: start;
    cursor: pointer;
  }
  .best button:is(:hover, [aria-pressed='true']) {
    background: var(--accent);
  }
  /* Only a long wait is seen to be one. */
  .bars button:disabled,
  .best button:disabled {
    opacity: 0.6;
    cursor: default;
    transition: opacity 0.1s 0.3s;
  }
  .bars button:focus-visible,
  .best button:focus-visible {
    outline: 2px solid var(--ring);
  }
  .best img {
    width: 2rem;
    height: 2rem;
    flex: none;
    border-radius: var(--radius-md);
    object-fit: cover;
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .stars {
    color: var(--option-orange);
    font-size: 0.75rem;
  }
  .tally li {
    display: flex;
    gap: 0.5rem;
    font-size: 0.875rem;
  }
  /* As far from the edge as the name in a button above or below it. */
  .tally li > span:first-child {
    padding-inline-start: 0.25rem;
  }
  .tally li > span:last-child:not(:first-child) {
    padding-inline-end: 0.25rem;
  }
  /* Comfortable density / coarse pointer touch targets (`>= 44px`). */
  :global([data-density='comfortable']) .best button {
    min-height: 2.75rem;
  }
  @media (pointer: coarse) {
    :global(html:not([data-density])) .best button {
      min-height: 2.75rem;
    }
  }
  @media (max-width: 40rem) {
    .figures {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }
</style>
