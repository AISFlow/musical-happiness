<!--
  The drawer that makes a catalog or changes one: its name, kind, icon and
  description. A catalog changed can be deleted, with every entry and photo of
  it, after the reader confirms. A workspace holds at most fifty catalogs: one
  more is refused, and the drawer says so.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { Catalog, CatalogCategory } from '$lib/state/catalog-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import type { CatalogHub } from './catalog-hub.svelte.ts';
  import { CATEGORIES, CATEGORY_ICONS } from './catalog.ts';
  import CatalogSheet from './CatalogSheet.svelte';
  import { categoryName } from './texts.ts';

  interface Props {
    open: boolean;
    hub: CatalogHub;
    /** The catalog to change; none makes a new one. */
    catalog: Catalog | undefined;
    returnFocus: () => HTMLElement | null | undefined;
    onSaved: (catalog: Catalog) => void;
    onDeleted: () => void;
  }

  let { open = $bindable(), hub, catalog, returnFocus, onSaved, onDeleted }: Props = $props();

  const uid = $props.id();
  const formId = `${uid}-form`;

  let title = $state('');
  let category = $state<CatalogCategory>('dining');
  let icon = $state('');
  let description = $state('');
  let saving = $state(false);
  let error = $state('');
  let confirming = $state(false);

  $effect.pre(() => {
    if (!open) return;
    const opened = catalog;
    untrack(() => {
      title = opened?.title ?? '';
      category = opened?.category ?? 'dining';
      icon = opened?.icon ?? '';
      description = opened?.description ?? '';
      error = '';
    });
  });

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    if (title.trim() === '') {
      error = m.catalog_name_required();
      return;
    }
    saving = true;
    error = '';
    const fields = {
      title: title.trim(),
      category,
      icon: icon.trim() || CATEGORY_ICONS[category],
      description: description.trim(),
    };
    try {
      const saved = catalog
        ? await hub.api.updateCatalog(hub.workspaceId, catalog.id, fields)
        : await hub.api.createCatalog(hub.workspaceId, fields);
      onSaved(saved);
      open = false;
    } catch (failure) {
      error =
        isBackendError(failure) && failure.status === 400 && !catalog
          ? m.catalog_limit_reached()
          : m.app_problem_save();
    } finally {
      saving = false;
    }
  }

  async function remove(): Promise<void> {
    if (!catalog || saving) return;
    saving = true;
    try {
      await hub.api.deleteCatalog(hub.workspaceId, catalog.id);
      onDeleted();
      open = false;
    } catch {
      error = m.app_problem_save();
    } finally {
      saving = false;
    }
  }
</script>

<CatalogSheet
  bind:open
  title={catalog ? m.catalog_edit() : m.catalog_new()}
  {returnFocus}
  testId="catalog-drawer"
>
  <form id={formId} class="form" onsubmit={save} novalidate>
    <label class="field">
      <span>{m.catalog_field_title()}</span>
      <Input data-testid="catalog-title" maxlength={100} required bind:value={title} />
    </label>
    <label class="field">
      <span>{m.catalog_field_category()}</span>
      <select class="choice" data-testid="catalog-category" bind:value={category}>
        {#each CATEGORIES as one (one)}
          <option value={one}>{CATEGORY_ICONS[one]} {categoryName(one)}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span>{m.catalog_field_icon()}</span>
      <Input
        data-testid="catalog-icon"
        maxlength={16}
        placeholder={CATEGORY_ICONS[category]}
        bind:value={icon}
      />
    </label>
    <label class="field">
      <span>{m.catalog_field_description()}</span>
      <Textarea
        data-testid="catalog-description"
        rows={3}
        maxlength={1000}
        bind:value={description}
      />
    </label>
    <p role="alert" class="error" data-testid="catalog-error">{error}</p>
  </form>

  {#snippet footer()}
    {#if catalog}
      <Button
        variant="ghost"
        class="foot-start text-destructive"
        data-testid="catalog-delete"
        disabled={saving}
        onclick={() => (confirming = true)}
      >
        {m.catalog_delete()}
      </Button>
    {/if}
    <Button variant="outline" onclick={() => (open = false)}>{m.catalog_cancel()}</Button>
    <Button type="submit" form={formId} data-testid="catalog-save" disabled={saving}>
      {m.catalog_save()}
    </Button>
  {/snippet}
</CatalogSheet>

<ConfirmDialog
  bind:open={confirming}
  title={m.catalog_delete_question({ title: catalog?.title ?? '' })}
  description={m.catalog_delete_description()}
  confirmLabel={m.catalog_delete()}
  destructive
  onConfirm={() => void remove()}
/>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 0.875rem;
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
  .error {
    margin: 0;
    color: var(--destructive);
    font-size: 0.875rem;
  }
  .error:empty {
    display: none;
  }
</style>
