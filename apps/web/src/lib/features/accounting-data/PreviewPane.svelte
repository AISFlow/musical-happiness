<!--
  The preview of an extraction: its usage class (licence class) overall and by table, its
  rows with each column labelled from the service, the spec as the service normalized it,
  and the hand-off of the rows, as CSV, to the academic studio (three-line tables, OLS),
  which the page opens (`openStudio`).
  A value of a provenance column traces where it came from (the lineage pane).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';

  import type { AccountingCell, AccountingColumn, AccountingPreview } from './documents.ts';
  import { csvOf } from './spec.ts';
  import { STUDIO_ROWS, type AccountingWorkbench } from './workbench.svelte.ts';

  interface Props {
    bench: AccountingWorkbench;
    /** Opens the academic studio on `csv`, read as `name`; returns a problem code if refused. */
    openStudio: (csv: string, name: string) => string | undefined;
  }

  let { bench, openStudio }: Props = $props();

  const uid = $props.id();
  let handing = $state(false);
  let studioProblem = $state.raw<{ forPreview: AccountingPreview; code: string } | undefined>();

  const preview = $derived(bench.preview);
  const activeStudioProblem = $derived(
    studioProblem && studioProblem.forPreview === preview ? studioProblem.code : undefined,
  );

  const shown = (cell: AccountingCell): string => (cell === null ? '' : String(cell));
  const heading = (column: AccountingColumn): string => column.label ?? column.name;

  async function openAcademic(): Promise<void> {
    if (handing || !bench.preview) return;
    handing = true;
    studioProblem = undefined;
    try {
      let rows = bench.preview;
      if (rows.rows.length < Math.min(rows.totalMatchedRows, STUDIO_ROWS)) {
        const more = await bench.expandPreview(STUDIO_ROWS);
        if (!more) return;
        rows = more;
      }
      const names = rows.columns.map((column) => column.name);
      const name = `accounting-${rows.specSha256.slice(0, 12) || 'preview'}.csv`;
      const problem = openStudio(csvOf(names, rows.rows), name);
      if (problem) studioProblem = { forPreview: rows, code: problem };
    } finally {
      handing = false;
    }
  }
</script>

<section
  class="grid min-w-0 gap-3 rounded-lg border bg-card p-4"
  aria-labelledby="{uid}-title"
  data-testid="accounting-preview"
>
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h2 id="{uid}-title" class="text-base font-semibold">{m.accounting_preview()}</h2>
    {#if preview}
      <p class="text-xs text-muted-foreground" data-testid="accounting-preview-count">
        {m.accounting_preview_rows({
          shown: String(preview.rows.length),
          total: String(preview.totalMatchedRows),
        })}
      </p>
    {/if}
  </div>

  {#if !preview}
    <p class="text-sm text-muted-foreground">{m.accounting_preview_empty()}</p>
  {:else}
    <div class="flex flex-wrap items-center gap-2 text-sm">
      <span class="text-muted-foreground">{m.accounting_license_class()}</span>
      <Badge variant="secondary" data-testid="accounting-license-class">
        {preview.licenseClass || '—'}
      </Badge>
      {#if preview.releaseId}
        <Badge variant="outline">{m.accounting_release({ id: preview.releaseId })}</Badge>
      {/if}
    </div>
    {#if preview.licenseClasses.length > 1}
      <details class="text-sm">
        <summary>{m.accounting_preview_tables()}</summary>
        <ul class="grid gap-0.5 pt-1">
          {#each preview.licenseClasses as [table, licence] (table)}
            <li><code>{table}</code> · {licence}</li>
          {/each}
        </ul>
      </details>
    {/if}

    <div class="rows" role="region" aria-labelledby="{uid}-title">
      <table class="text-sm">
        <thead>
          <tr>
            {#each preview.columns as column (column.name)}
              <th scope="col" data-role={column.role}>
                <span class="block font-medium">{heading(column)}</span>
                {#if column.unit}<span class="text-xs text-muted-foreground">
                    {column.unit}
                  </span>{/if}
              </th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each preview.rows as row (row)}
            <tr>
              {#each preview.columns as column (column.name)}
                {@const cell = row[column.name] ?? null}
                {@const text = shown(cell)}
                <td class:number={typeof cell === 'number'}>
                  {#if text !== '' && bench.canTrace(column)}
                    <button
                      type="button"
                      class="trace"
                      aria-pressed={bench.traced?.column === column.name &&
                        bench.traced.obsId === text}
                      aria-label={m.accounting_trace({
                        column: heading(column),
                        value: text,
                      })}
                      data-testid="accounting-trace"
                      onclick={() => void bench.trace(column, text)}
                    >
                      {text}
                    </button>
                  {:else}
                    {text}
                  {/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>

    {#if preview.canonicalSpecToml}
      <details class="text-sm">
        <summary>{m.accounting_canonical()}</summary>
        <pre
          class="canonical font-mono"
          data-testid="accounting-canonical">{preview.canonicalSpecToml}</pre>
        {#if preview.specSha256}
          <p class="text-xs text-muted-foreground">
            {m.accounting_spec_sha({ sha: preview.specSha256.slice(0, 16) })}
          </p>
        {/if}
      </details>
    {/if}

    <div class="grid gap-1">
      <div>
        <Button
          variant="outline"
          class="roomy:min-h-touch"
          disabled={handing || preview.rows.length === 0}
          data-testid="accounting-open-academic"
          onclick={() => void openAcademic()}
        >
          {m.accounting_open_academic()}
        </Button>
      </div>
      <p class="text-xs text-muted-foreground">{m.accounting_open_academic_hint()}</p>
      {#if activeStudioProblem}
        <p class="text-sm text-destructive" role="alert" data-testid="accounting-studio-problem">
          {m.accounting_problem_studio()}
        </p>
      {/if}
    </div>
  {/if}
</section>

<style>
  .rows {
    max-height: 26rem;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-md, 0.375rem);
  }
  table {
    border-collapse: collapse;
    min-width: 100%;
  }
  th,
  td {
    padding: 0.25rem 0.5rem;
    border-bottom: 1px solid var(--border);
    text-align: start;
    white-space: nowrap;
    vertical-align: top;
  }
  th {
    position: sticky;
    top: 0;
    background: var(--card);
  }
  th[data-role='provenance'] {
    font-style: italic;
  }
  td.number {
    text-align: end;
    font-variant-numeric: tabular-nums;
  }
  .trace {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
    min-height: 1.5rem;
  }
  .trace[aria-pressed='true'] {
    background: var(--accent);
  }
  .trace:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .canonical {
    max-height: 12rem;
    overflow: auto;
    padding: 0.5rem;
    white-space: pre-wrap;
    font-size: 0.75rem;
  }
</style>
