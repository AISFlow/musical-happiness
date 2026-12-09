<!--
  The right pane of the accounting data workbench: where the value traced last came from,
  as the service resolves it (its raw source, locator and resolver) with an excerpt of the
  original, whose usage class is shown with it.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Badge } from '$lib/ui/badge/index.js';

  import { problemText } from './problem-text.ts';
  import type { AccountingWorkbench } from './workbench.svelte.ts';

  let { bench }: { bench: AccountingWorkbench } = $props();

  const uid = $props.id();
  const found = $derived(bench.lineage);
</script>

<aside
  class="grid content-start gap-3 rounded-lg border bg-card p-4"
  aria-labelledby="{uid}-title"
  data-testid="accounting-lineage"
>
  <h2 id="{uid}-title" class="text-base font-semibold">{m.accounting_lineage()}</h2>
  {#if bench.traced}
    <p class="text-sm">
      <code>
        {m.accounting_lineage_of({ column: bench.traced.column, value: bench.traced.obsId })}
      </code>
    </p>
  {/if}
  <div aria-live="polite">
    {#if bench.tracing}
      <p class="text-sm text-muted-foreground" role="status">{m.accounting_lineage_tracing()}</p>
    {:else if bench.lineageProblem}
      <p class="text-sm text-destructive" role="alert">{problemText(bench.lineageProblem)}</p>
    {:else if found}
      <dl class="facts text-sm">
        {#if found.table}
          <dt>{m.accounting_lineage_table()}</dt>
          <dd><code>{found.table}</code></dd>
        {/if}
        <dt>{m.accounting_lineage_raw()}</dt>
        <dd><code>{found.rawId}</code></dd>
        <dt>{m.accounting_lineage_locator()}</dt>
        <dd><code>{found.locator}</code></dd>
        <dt>{m.accounting_lineage_resolver()}</dt>
        <dd><code>{found.resolver}</code></dd>
        <dt>{m.accounting_license_class()}</dt>
        <dd><Badge variant="outline">{found.licenseClass || '—'}</Badge></dd>
      </dl>
      <h3 class="text-sm font-medium">{m.accounting_lineage_snippet()}</h3>
      <pre class="snippet font-mono" data-testid="accounting-lineage-snippet">{found.snippet}</pre>
      {#if found.truncated}
        <p class="text-xs text-muted-foreground">
          {m.accounting_lineage_truncated({ max: String(found.maxSnippetBytes) })}
        </p>
      {/if}
    {:else}
      <p class="text-sm text-muted-foreground">{m.accounting_lineage_hint()}</p>
    {/if}
  </div>
</aside>

<style>
  .facts {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 0.25rem 0.75rem;
  }
  .facts dt {
    color: var(--muted-foreground);
  }
  .facts dd {
    overflow-wrap: anywhere;
  }
  .snippet {
    max-height: 20rem;
    overflow: auto;
    padding: 0.5rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md, 0.375rem);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    font-size: 0.75rem;
  }
</style>
