<!--
  The left pane of the accounting data workbench: the release the service publishes, its
  curated views as presets, and its dictionary of variables, searched by name, label or
  category. Every entry is the service's; choosing one changes the specification.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import type { AccountingVariable } from './documents.ts';
  import type { AccountingWorkbench } from './workbench.svelte.ts';

  let { bench }: { bench: AccountingWorkbench } = $props();

  /** The most variables listed at once: a dictionary can be long. */
  const SHOWN = 80;
  const uid = $props.id();

  let query = $state('');

  const release = $derived(bench.status?.release);
  const dictionary = $derived(bench.dictionary);
  const matching = $derived.by((): AccountingVariable[] => {
    const all = dictionary?.variables ?? [];
    const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length === 0) return all;
    return all.filter((variable) => {
      const said = `${variable.name} ${variable.label} ${variable.category}`.toLowerCase();
      return words.every((word) => said.includes(word));
    });
  });
  const chosen = $derived(new Set(bench.draft.variables));
</script>

<aside class="catalog grid content-start gap-4" aria-label={m.accounting_dictionary()}>
  {#if release}
    <section class="grid gap-1.5 rounded-lg border bg-card p-3" data-testid="accounting-release">
      <div class="flex flex-wrap items-center gap-2">
        <Badge variant="secondary">{m.accounting_release({ id: release.releaseId })}</Badge>
        {#if release.licenseClass}
          <Badge variant="outline" title={m.accounting_license_class()}>
            {release.licenseClass}
          </Badge>
        {/if}
      </div>
      <p class="text-xs text-muted-foreground">
        {m.accounting_release_tables({ count: String(release.tableCount) })}
        {#if dictionary?.version}
          · {m.accounting_dictionary_version({ version: dictionary.version })}
        {/if}
      </p>
      {#if release.note}<p class="text-xs text-muted-foreground">{release.note}</p>{/if}
    </section>
  {/if}

  <section class="grid gap-2" aria-labelledby="{uid}-presets">
    <h2 id="{uid}-presets" class="text-sm font-medium">{m.accounting_presets()}</h2>
    {#if dictionary && dictionary.views.length > 0}
      <ul class="grid gap-1.5">
        {#each dictionary.views as view (view.name)}
          <li>
            <button
              type="button"
              class="choice"
              aria-pressed={bench.draft.curatedView === view.name}
              title={view.description || undefined}
              data-testid="accounting-preset"
              onclick={() => {
                bench.applyView(view);
              }}
            >
              <span class="text-sm font-medium">{view.label}</span>
              {#if view.grain.length > 0}
                <span class="text-xs text-muted-foreground">{view.grain.join(' · ')}</span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="text-xs text-muted-foreground">{m.accounting_presets_empty()}</p>
    {/if}
  </section>

  <section class="grid gap-2" aria-labelledby="{uid}-dictionary">
    <h2 id="{uid}-dictionary" class="text-sm font-medium">{m.accounting_dictionary()}</h2>
    <Input
      type="search"
      bind:value={query}
      aria-label={m.accounting_dictionary_search()}
      placeholder={m.accounting_dictionary_search()}
      data-testid="accounting-dictionary-search"
      class="roomy:h-touch roomy:text-base"
    />
    {#if bench.editingToml}
      <p class="text-xs text-muted-foreground" data-testid="accounting-dictionary-toml-hint">
        {m.accounting_dictionary_toml_disabled()}
      </p>
    {/if}
    {#if matching.length === 0}
      <p class="text-xs text-muted-foreground">{m.accounting_dictionary_empty()}</p>
    {:else}
      <ul class="variables grid gap-1">
        {#each matching.slice(0, SHOWN) as variable (variable.name)}
          <li>
            <button
              type="button"
              class="choice"
              disabled={bench.editingToml}
              aria-pressed={!bench.editingToml && chosen.has(variable.name)}
              title={variable.definition || undefined}
              data-testid="accounting-variable"
              data-variable={variable.name}
              onclick={() => {
                bench.toggleVariable(variable.name);
              }}
            >
              <span class="text-sm">{variable.label}</span>
              <span class="text-xs text-muted-foreground">
                <code>{variable.name}</code>
                {#if variable.unit}· {variable.unit}{/if}
                {#if variable.category}· {variable.category}{/if}
                {#if variable.licenseClass}· {variable.licenseClass}{/if}
              </span>
            </button>
          </li>
        {/each}
      </ul>
      {#if matching.length > SHOWN}
        <p class="text-xs text-muted-foreground">
          {m.accounting_dictionary_more({ count: String(matching.length - SHOWN) })}
        </p>
      {/if}
    {/if}
  </section>
</aside>

<style>
  .choice {
    display: grid;
    width: 100%;
    gap: 0.125rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md, 0.375rem);
    padding: 0.375rem 0.5rem;
    text-align: start;
    min-height: 2.75rem;
    overflow-wrap: anywhere;
  }
  .choice:hover:not(:disabled) {
    background: var(--accent);
  }
  .choice:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .choice:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  .choice[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--accent);
  }
  .variables {
    max-height: 28rem;
    overflow: auto;
    padding-inline-end: 0.125rem;
  }
</style>
