<!--
  The comparison as a table (`compareTable`): its first row and its first column stay in
  view while the rest is scrolled, both ways, within a region of its own.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ExportCell } from '$lib/logic/properties.ts';

  let { rows }: { rows: readonly (readonly ExportCell[])[] } = $props();

  const heads = $derived(rows[0] ?? []);
  const body = $derived(rows.slice(1));
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex (a region that scrolls is reached by the keys) -->
<div
  class="region rounded-md border"
  role="region"
  aria-label={m.library_compare_title()}
  tabindex="0"
  data-testid="library-compare-matrix"
>
  <table>
    <thead>
      <tr>
        {#each heads as head, at (at)}
          <th scope="col">{head}</th>
        {/each}
      </tr>
    </thead>
    <tbody>
      {#each body as row, line (line)}
        <tr>
          {#each row as cell, at (at)}
            {#if at === 0}
              <th scope="row">{cell}</th>
            {:else if typeof cell === 'string' && cell.startsWith('https://doi.org/')}
              <td><a href={cell} target="_blank" rel="noopener noreferrer">{cell}</a></td>
            {:else}
              <td>{cell}</td>
            {/if}
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  .region {
    flex: 1 1 auto;
    min-height: 14rem;
    overflow: auto;
    overscroll-behavior: contain;
  }

  /* Its own borders: those of a collapsed table are left behind by what is sticky. */
  table {
    width: max-content;
    min-width: 100%;
    border-spacing: 0;
    font-size: 0.8125rem;
    line-height: 1.45;
  }

  th,
  td {
    min-width: 7rem;
    max-width: min(22rem, 60vw);
    padding: 0.5rem 0.75rem;
    border-block-end: 1px solid var(--border);
    border-inline-end: 1px solid var(--border);
    background: var(--popover);
    text-align: start;
    vertical-align: top;
    white-space: pre-line;
    overflow-wrap: anywhere;
  }

  th {
    background: var(--muted);
    font-weight: 600;
  }

  thead th {
    position: sticky;
    inset-block-start: 0;
    z-index: 1;
  }

  th:first-child {
    position: sticky;
    inset-inline-start: 0;
    z-index: 1;
    min-width: 0;
    max-width: min(11rem, 30vw);
  }

  thead th:first-child {
    z-index: 2;
  }

  a {
    text-decoration: underline;
  }
</style>
