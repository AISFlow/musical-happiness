<!--
  The drawer that brings Google Maps' saved places into the catalogs: one or
  more Takeout files (Saved Places.json, a saved list's CSV), each read by the
  server offline into a catalog, the one chosen or the one named after the
  file, made if the workspace has none of that name. What each file did is said
  as it is done, with what it skipped; a place already there is not added again.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { importProblem } from '$lib/state/import-problem.ts';
  import ImportWarnings from '$lib/components/import-warnings/ImportWarnings.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { CatalogCategory, CatalogPlacesImported } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { CatalogHub } from './catalog-hub.svelte.ts';
  import { CATEGORIES, CATEGORY_ICONS } from './catalog.ts';
  import CatalogSheet from './CatalogSheet.svelte';
  import { categoryName } from './texts.ts';

  interface Props {
    open: boolean;
    hub: CatalogHub;
    /** The catalog shown, which the places go to unless another is chosen. */
    selected: string | undefined;
    returnFocus: () => HTMLElement | null | undefined;
    /** Places went into `catalogId`: the screen reads its catalogs and entries again. */
    onImported: (catalogId: string) => void;
  }

  let { open = $bindable(), hub, selected, returnFocus, onImported }: Props = $props();

  const uid = $props.id();
  const formId = `${uid}-form`;

  /** What one file came to: the catalog's answer, or why it failed. */
  type Outcome = { name: string } & (
    { imported: CatalogPlacesImported; why?: never } | { imported?: never; why: string }
  );

  let files = $state.raw<File[]>([]);
  let target = $state('');
  // A saved list mixes kinds of places: a new catalog is of none, as the server makes one.
  let category = $state<CatalogCategory>('other');
  let working = $state('');
  let outcomes = $state.raw<Outcome[]>([]);
  let session = 0;

  // Each opening starts afresh, its target the catalog shown then; a closing ends the
  // files still being sent, and so does the drawer going away unclosed (a route left).
  $effect.pre(() => {
    const isOpen = open;
    untrack(() => {
      session += 1;
      if (!isOpen) return;
      files = [];
      target = selected ?? '';
      working = '';
      outcomes = [];
    });
    return () => {
      session += 1;
    };
  });

  /** Why a file was not imported, as its reader can act on it. */
  function whyFailed(failure: unknown, intoNew: boolean): string {
    return importProblem(failure, (other) => {
      if (!isBackendError(other)) return m.app_problem_network();
      // A new catalog's title is the file's, cut to fit: refused, it is past the 50 a
      // workspace holds.
      const full = other.status === 400 && other.refusalAt('/title')?.reason === 'too_long';
      if (intoNew && full) return m.catalog_limit_reached();
      return m.import_problem_failed();
    });
  }

  async function run(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working || files.length === 0) return;
    const mySession = session;
    const chosen = files;
    outcomes = [];
    const into = target;
    const kind = category;
    for (const file of chosen) {
      working = file.name;
      let outcome: Outcome;
      try {
        const imported = await hub.api.importPlaces(hub.workspaceId, file, {
          catalogId: into || undefined,
          category: kind,
        });
        // The places are kept whether or not the drawer is still open: the screen follows.
        onImported(imported.catalog.id);
        outcome = { name: file.name, imported };
      } catch (failure) {
        outcome = { name: file.name, why: whyFailed(failure, into === '') };
      }
      if (mySession !== session) return;
      outcomes = [...outcomes, outcome];
    }
    working = '';
  }
</script>

<CatalogSheet bind:open title={m.catalog_import_title()} {returnFocus} testId="catalog-import">
  <form id={formId} class="form" onsubmit={run} novalidate>
    <p class="hint">{m.catalog_import_hint()}</p>
    <label class="field">
      <span>{m.catalog_import_files()}</span>
      <input
        type="file"
        multiple
        accept=".json,.geojson,.csv,application/json,application/geo+json,text/csv"
        disabled={working !== ''}
        onchange={(event) => {
          files = [...(event.currentTarget.files ?? [])];
        }}
        data-testid="catalog-import-files"
      />
    </label>
    <label class="field">
      <span>{m.catalog_import_target()}</span>
      <select
        class="choice"
        bind:value={target}
        disabled={working !== ''}
        data-testid="catalog-import-target"
      >
        <option value="">{m.catalog_import_target_new()}</option>
        {#each hub.catalogs as catalog (catalog.id)}
          <option value={catalog.id}>
            {catalog.icon || CATEGORY_ICONS[catalog.category]}
            {catalog.title}
          </option>
        {/each}
      </select>
    </label>
    {#if target === ''}
      <label class="field">
        <span>{m.catalog_import_category()}</span>
        <select
          class="choice"
          bind:value={category}
          disabled={working !== ''}
          data-testid="catalog-import-category"
        >
          {#each CATEGORIES as one (one)}
            <option value={one}>{CATEGORY_ICONS[one]} {categoryName(one)}</option>
          {/each}
        </select>
      </label>
    {/if}
    <div class="outcomes" role="status" aria-live="polite" data-testid="catalog-import-outcomes">
      {#each outcomes as outcome, index (`${index}:${outcome.name}`)}
        {#if outcome.imported}
          <p>
            {m.catalog_import_done({
              title: outcome.imported.catalog.title,
              added: outcome.imported.added,
              placed: outcome.imported.placed,
              existing: outcome.imported.existing,
              skipped: outcome.imported.skipped,
            })}
          </p>
          {#if outcome.imported.overLimit > 0}
            <p>{m.catalog_import_over_limit({ count: outcome.imported.overLimit })}</p>
          {/if}
          <ImportWarnings
            warnings={outcome.imported.warnings}
            leftOut={outcome.imported.warningsLeftOut}
            testId="catalog-import-warnings"
          />
        {:else}
          <p class="failed">{m.catalog_import_failed({ name: outcome.name, why: outcome.why })}</p>
        {/if}
      {/each}
      {#if working}
        <p>{m.catalog_import_working({ name: working })}</p>
      {/if}
    </div>
  </form>

  {#snippet footer()}
    <Button variant="outline" onclick={() => (open = false)}>{m.catalog_cancel()}</Button>
    <Button
      type="submit"
      form={formId}
      disabled={working !== '' || files.length === 0}
      data-testid="catalog-import-submit"
    >
      {m.catalog_import_submit()}
    </Button>
  {/snippet}
</CatalogSheet>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 0.875rem;
  }

  .hint {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.8125rem;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 0.375rem;
    font-size: 0.875rem;
  }

  .field > span {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    font-weight: 600;
  }

  .field input {
    max-width: 100%;
  }

  .outcomes {
    display: grid;
    gap: 0.5rem;
    font-size: 0.875rem;
  }

  .outcomes p {
    margin: 0;
  }

  .failed {
    color: var(--destructive);
  }
</style>
