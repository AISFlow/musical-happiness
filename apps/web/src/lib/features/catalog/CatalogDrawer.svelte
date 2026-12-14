<!--
  The drawer that makes a catalog or changes one: its name, kind, icon and
  description. A catalog changed can be deleted, with every entry and photo of
  it, after the reader confirms. A workspace holds at most fifty catalogs: one
  more is refused, and the drawer says so.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { CATALOG } from '$lib/api/contract-bounds.ts';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { Catalog, CatalogCategory } from '$lib/state/catalog-types.ts';
  import { administers } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import type { CatalogHub } from './catalog-hub.svelte.ts';
  import { CATEGORIES } from './catalog.ts';
  import CatalogCategoryIcon from './CatalogCategoryIcon.svelte';
  import CatalogSheet from './CatalogSheet.svelte';
  import { categoryName } from './texts.ts';

  interface Props {
    open: boolean;
    hub: CatalogHub;
    workspace: Workspace;
    /** The catalog to change; none makes a new one. */
    catalog: Catalog | undefined;
    returnFocus: () => HTMLElement | null | undefined;
    onSaved: (catalog: Catalog) => void;
    onDeleted: () => void;
  }

  let {
    open = $bindable(),
    hub,
    workspace,
    catalog,
    returnFocus,
    onSaved,
    onDeleted,
  }: Props = $props();

  const uid = $props.id();
  const formId = `${uid}-form`;

  let title = $state('');
  let category = $state<CatalogCategory>('dining');
  let icon = $state('');
  let description = $state('');
  let saving = $state(false);
  let error = $state('');
  let confirming = $state(false);
  let session = 0;

  const canDelete = $derived(
    catalog !== undefined && (administers(workspace) || workspace.me?.id === catalog.createdBy),
  );

  $effect.pre(() => {
    const isOpen = open;
    const opened = catalog;
    untrack(() => {
      session += 1;
      saving = false;
      confirming = false;
      if (!isOpen) return;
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
    const mySession = session;
    const target = catalog;
    saving = true;
    error = '';
    const fields = {
      title: title.trim(),
      category,
      icon: icon.trim(),
      description: description.trim(),
    };
    try {
      const saved = target
        ? await hub.api.updateCatalog(hub.workspaceId, target.id, fields)
        : await hub.api.createCatalog(hub.workspaceId, fields);
      onSaved(saved);
      if (mySession !== session) return;
      open = false;
    } catch (failure) {
      if (mySession !== session) return;
      error =
        isBackendError(failure) && failure.status === 400 && !target
          ? m.catalog_limit_reached()
          : m.app_problem_save();
    } finally {
      if (mySession === session) saving = false;
    }
  }

  async function remove(): Promise<void> {
    const target = catalog;
    if (!target || !canDelete || saving) return;
    const mySession = session;
    saving = true;
    try {
      await hub.api.deleteCatalog(hub.workspaceId, target.id);
      onDeleted();
      if (mySession !== session) return;
      open = false;
    } catch {
      if (mySession !== session) return;
      error = m.app_problem_save();
    } finally {
      if (mySession === session) saving = false;
    }
  }

  function keepWhileConfirming(): boolean {
    if (!confirming) return false;
    confirming = false;
    return true;
  }
</script>

<CatalogSheet
  bind:open
  title={catalog ? m.catalog_edit() : m.catalog_new()}
  {returnFocus}
  stays={keepWhileConfirming}
  testId="catalog-drawer"
>
  <form id={formId} class="form" onsubmit={save} novalidate>
    <label class="field">
      <span>{m.catalog_field_title()}</span>
      <Input
        data-testid="catalog-title"
        maxlength={CATALOG.titleMaxChars}
        required
        bind:value={title}
      />
    </label>
    <label class="field">
      <span>{m.catalog_field_category()}</span>
      <select class="choice" data-testid="catalog-category" bind:value={category}>
        {#each CATEGORIES as one (one)}
          <option value={one}>{categoryName(one)}</option>
        {/each}
      </select>
    </label>
    <label class="field">
      <span>{m.catalog_field_icon()}</span>
      <div class="icon-field">
        <span class="icon-preview" aria-hidden="true">
          <CatalogCategoryIcon {category} {icon} />
        </span>
        <Input data-testid="catalog-icon" maxlength={CATALOG.iconMaxChars} bind:value={icon} />
      </div>
    </label>
    <label class="field">
      <span>{m.catalog_field_description()}</span>
      <Textarea
        data-testid="catalog-description"
        rows={3}
        maxlength={CATALOG.descriptionMaxChars}
        bind:value={description}
      />
    </label>
    <p role="alert" class="error" data-testid="catalog-error">{error}</p>
  </form>

  {#snippet footer()}
    {#if canDelete}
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

{#if canDelete}
  <ConfirmDialog
    bind:open={confirming}
    title={m.catalog_delete_question({ title: catalog?.title ?? '' })}
    description={m.catalog_delete_description()}
    confirmLabel={m.catalog_delete()}
    destructive
    onConfirm={() => void remove()}
  />
{/if}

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
  .icon-field {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .icon-preview {
    display: grid;
    place-items: center;
    width: 2.25rem;
    height: 2.25rem;
    flex: none;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--muted);
    color: var(--muted-foreground);
    font-size: 1rem;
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
