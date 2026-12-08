<!--
  The drawer that records an entry or changes one: what it is, its rating in
  half stars, the day, a one-line review, tags, notes, its place (read by the
  server, offline, from a pasted Google or Apple Maps link or coordinates) and
  a cover photo. An entry recorded whose photo is then refused stays recorded:
  saving again changes it, and does not record it twice.
-->
<script lang="ts">
  import ImageIcon from '@lucide/svelte/icons/image';
  import { untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { CatalogEntry } from '$lib/state/catalog-types.ts';
  import { administers } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import type { CatalogHub } from './catalog-hub.svelte.ts';
  import {
    COVER_MAX_BYTES,
    createRequestOf,
    draftOf,
    NOTES_MAX,
    ONE_LINER_MAX,
    patchRequestOf,
    placed,
    starsNumber,
    starsText,
    TITLE_MAX,
  } from './catalog.ts';
  import CatalogSheet from './CatalogSheet.svelte';

  interface Props {
    open: boolean;
    hub: CatalogHub;
    workspace: Workspace;
    /** The entry to change; none records a new one. */
    entry: CatalogEntry | undefined;
    /** The catalog a new entry goes in, unless the form chooses another. */
    catalogId: string;
    returnFocus: () => HTMLElement | null | undefined;
    onChanged: () => void;
  }

  let {
    open = $bindable(),
    hub,
    workspace,
    entry,
    catalogId,
    returnFocus,
    onChanged,
  }: Props = $props();

  const uid = $props.id();
  const formId = `${uid}-form`;

  let current = $state.raw<CatalogEntry | undefined>(undefined);
  let draft = $state(draftOf(undefined, ''));
  let photo = $state.raw<File | undefined>(undefined);
  let dropCover = $state(false);
  let saving = $state(false);
  let error = $state('');
  let confirming = $state(false);
  let photoInput = $state<HTMLInputElement | undefined>(undefined);
  let session = 0;

  const canDelete = $derived(
    current !== undefined && (administers(workspace) || workspace.me?.id === current.createdBy),
  );

  // Each opening starts from the entry opened, or from nothing; closing invalidates any
  // in-flight save or delete so a late response never corrupts a reopened drawer.
  $effect.pre(() => {
    const isOpen = open;
    const opened = entry;
    const into = catalogId;
    untrack(() => {
      session += 1;
      saving = false;
      confirming = false;
      if (!isOpen) return;
      current = opened;
      draft = draftOf(opened, into);
      photo = undefined;
      dropCover = false;
      error = '';
    });
  });

  const coverUrl = $derived(
    current && !dropCover ? hub.api.coverUrl(hub.workspaceId, current) : undefined,
  );
  const preview = $derived(photo ? URL.createObjectURL(photo) : undefined);
  $effect(() => {
    const shown = preview;
    return () => {
      if (shown) URL.revokeObjectURL(shown);
    };
  });

  function problemOf(failure: unknown): string {
    if (isBackendError(failure)) {
      if (failure.status === 413) return m.catalog_entry_cover_too_large();
      if (failure.status === 422) return m.catalog_entry_cover_refused();
      if (failure.status === 507) return m.catalog_storage_full();
      if (failure.status === 400 && failure.refusalAt('/locationText')) {
        return m.catalog_location_unread();
      }
    }
    return m.app_problem_save();
  }

  function chosePhoto(event: Event & { currentTarget: HTMLInputElement }): void {
    const file = event.currentTarget.files?.[0];
    error = '';
    if (file && file.size > COVER_MAX_BYTES) {
      error = m.catalog_entry_cover_too_large();
      event.currentTarget.value = '';
      return;
    }
    photo = file;
    if (file) dropCover = false;
  }

  /** Records the entry, or changes it; returns it as the server keeps it. */
  async function written(mySession: number): Promise<CatalogEntry> {
    const ws = hub.workspaceId;
    if (!current) {
      const made = await hub.api.createEntry(ws, draft.catalogId, createRequestOf(draft));
      if (mySession === session) {
        current = made;
        draft = draftOf(made, made.catalogId);
      }
      return made;
    }
    const patch = patchRequestOf(current, draft);
    if (Object.keys(patch).length === 0) return current;
    const changed = await hub.api.updateEntry(ws, current.catalogId, current.id, patch);
    if (mySession === session) {
      current = changed;
      draft = draftOf(changed, changed.catalogId);
    }
    return changed;
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    if (draft.title.trim() === '') {
      error = m.catalog_entry_title_required();
      return;
    }
    const mySession = session;
    const chosenPhoto = photo;
    const shouldDropCover = dropCover;
    saving = true;
    error = '';
    let wrote = false;
    try {
      let saved = await written(mySession);
      wrote = true;
      hub.showEntry(saved);
      if (chosenPhoto) {
        saved = await hub.api.putCover(hub.workspaceId, saved.catalogId, saved.id, chosenPhoto);
      } else if (shouldDropCover && saved.cover) {
        saved = await hub.api.removeCover(hub.workspaceId, saved.catalogId, saved.id);
      }
      hub.showEntry(saved);
      onChanged();
      if (mySession !== session) return;
      current = saved;
      draft = draftOf(saved, saved.catalogId);
      open = false;
    } catch (failure) {
      if (wrote) onChanged();
      if (mySession !== session) return;
      error = problemOf(failure);
    } finally {
      if (mySession === session) saving = false;
    }
  }

  async function remove(): Promise<void> {
    const gone = current;
    if (!gone || !canDelete || saving) return;
    const mySession = session;
    saving = true;
    try {
      await hub.api.deleteEntry(hub.workspaceId, gone.catalogId, gone.id);
      hub.forgetEntry(gone.id);
      onChanged();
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
  title={current ? m.catalog_entry_edit() : m.catalog_add_entry()}
  {returnFocus}
  stays={keepWhileConfirming}
  testId="catalog-entry-drawer"
>
  <form id={formId} class="form" onsubmit={save} novalidate>
    {#if !current}
      <label class="field">
        <span>{m.catalog_entry_catalog()}</span>
        <select class="choice" data-testid="catalog-entry-catalog" bind:value={draft.catalogId}>
          {#each hub.catalogs as catalog (catalog.id)}
            <option value={catalog.id}>{catalog.icon} {catalog.title}</option>
          {/each}
        </select>
      </label>
    {/if}
    <label class="field">
      <span>{m.catalog_entry_title()}</span>
      <Input
        data-testid="catalog-entry-title"
        maxlength={TITLE_MAX}
        required
        bind:value={draft.title}
      />
    </label>
    <label class="field">
      <span>{m.catalog_entry_subtitle()}</span>
      <Input data-testid="catalog-entry-subtitle" maxlength={200} bind:value={draft.subtitle} />
    </label>
    <div class="field">
      <label for={`${uid}-rating`}>{m.catalog_entry_rating()}</label>
      <div class="rating">
        <input
          id={`${uid}-rating`}
          type="range"
          min="0"
          max="10"
          step="1"
          data-testid="catalog-entry-rating"
          aria-valuetext={draft.ratingHalf > 0
            ? m.catalog_rating_label({ stars: starsNumber(draft.ratingHalf) })
            : m.catalog_no_rating()}
          bind:value={draft.ratingHalf}
        />
        <output for={`${uid}-rating`} class="stars">
          {draft.ratingHalf > 0
            ? `${starsText(draft.ratingHalf)} ${starsNumber(draft.ratingHalf)}`
            : m.catalog_no_rating()}
        </output>
      </div>
    </div>
    <label class="field">
      <span>{m.catalog_entry_day()}</span>
      <Input type="date" data-testid="catalog-entry-day" bind:value={draft.experiencedOn} />
    </label>
    <label class="field">
      <span>{m.catalog_entry_one_liner()}</span>
      <Input
        data-testid="catalog-entry-one-liner"
        maxlength={ONE_LINER_MAX}
        bind:value={draft.oneLiner}
      />
    </label>
    <label class="field">
      <span>{m.catalog_entry_tags()}</span>
      <Input data-testid="catalog-entry-tags" placeholder="#ramen, seoul" bind:value={draft.tags} />
    </label>
    <fieldset class="field place">
      <legend>{m.catalog_entry_place()}</legend>
      {#if current && placed(current) && !draft.clearPlace}
        <p class="placed" data-testid="catalog-entry-placed">
          {m.catalog_entry_placed_at({
            place: current.placeName || `${current.lat.toFixed(4)}, ${current.lng.toFixed(4)}`,
          })}
          <button type="button" class="link" onclick={() => (draft.clearPlace = true)}>
            {m.catalog_entry_clear_place()}
          </button>
        </p>
      {/if}
      <label class="field">
        <span>{m.catalog_entry_location()}</span>
        <Input
          data-testid="catalog-entry-location"
          inputmode="url"
          placeholder="https://maps.google.com/… · 37.5665, 126.9780"
          aria-describedby={`${uid}-location-hint`}
          bind:value={draft.locationText}
        />
      </label>
      <p id={`${uid}-location-hint`} class="hint">{m.catalog_entry_location_hint()}</p>
      <div class="pair">
        <label class="field">
          <span>{m.catalog_entry_place_name()}</span>
          <Input
            data-testid="catalog-entry-place-name"
            maxlength={200}
            bind:value={draft.placeName}
          />
        </label>
        <label class="field">
          <span>{m.catalog_entry_region()}</span>
          <Input data-testid="catalog-entry-region" maxlength={100} bind:value={draft.region} />
        </label>
      </div>
    </fieldset>
    <div class="field">
      <span id={`${uid}-cover`}>{m.catalog_entry_cover()}</span>
      <div class="cover">
        {#if preview ?? coverUrl}
          <img src={preview ?? coverUrl} alt="" data-testid="catalog-entry-cover-preview" />
        {:else}
          <span class="no-cover" aria-hidden="true"><ImageIcon /></span>
        {/if}
        <div class="cover-actions">
          <input
            bind:this={photoInput}
            type="file"
            accept="image/jpeg,image/png,image/webp,image/gif,image/avif"
            aria-labelledby={`${uid}-cover`}
            data-testid="catalog-entry-cover"
            onchange={chosePhoto}
          />
          {#if photo ?? coverUrl}
            <button
              type="button"
              class="link"
              data-testid="catalog-entry-cover-remove"
              onclick={() => {
                photo = undefined;
                dropCover = true;
                if (photoInput) photoInput.value = '';
              }}
            >
              {m.catalog_entry_cover_remove()}
            </button>
          {/if}
        </div>
      </div>
    </div>
    <label class="field">
      <span>{m.catalog_entry_notes()}</span>
      <Textarea
        data-testid="catalog-entry-notes"
        rows={4}
        maxlength={NOTES_MAX}
        bind:value={draft.notes}
      />
    </label>
    <p role="alert" class="error" data-testid="catalog-entry-error">{error}</p>
  </form>

  {#snippet footer()}
    {#if canDelete}
      <Button
        variant="ghost"
        class="foot-start text-destructive"
        data-testid="catalog-entry-delete"
        disabled={saving}
        onclick={() => (confirming = true)}
      >
        {m.catalog_entry_delete()}
      </Button>
    {/if}
    <Button variant="outline" onclick={() => (open = false)}>{m.catalog_cancel()}</Button>
    <Button type="submit" form={formId} data-testid="catalog-entry-save" disabled={saving}>
      {m.catalog_save()}
    </Button>
  {/snippet}
</CatalogSheet>

{#if canDelete}
  <ConfirmDialog
    bind:open={confirming}
    title={m.catalog_entry_delete_question({ title: current?.title ?? '' })}
    description={m.catalog_entry_delete_description()}
    confirmLabel={m.catalog_entry_delete()}
    destructive
    onConfirm={() => void remove()}
  />
{/if}

<style>
  .form,
  .field,
  .cover-actions {
    display: flex;
    flex-direction: column;
  }
  .form {
    gap: 0.875rem;
  }
  .field {
    gap: 0.375rem;
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
    font-size: 0.875rem;
  }
  .field > span,
  .field > label,
  legend {
    color: var(--muted-foreground);
    font-size: 0.8125rem;
    font-weight: 600;
  }
  legend {
    margin-bottom: 0.375rem;
  }
  .place {
    gap: 0.5rem;
  }
  .pair {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.5rem;
  }
  .rating {
    display: flex;
    align-items: center;
    gap: 0.75rem;
  }
  .rating input {
    flex: 1;
    min-width: 0;
    accent-color: var(--option-orange);
  }
  .stars {
    min-width: 7rem;
    color: var(--option-orange);
    font-variant-numeric: tabular-nums;
  }
  .hint,
  .placed {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--primary);
    font-size: 0.8125rem;
    text-decoration: underline;
    cursor: pointer;
  }
  .cover {
    display: flex;
    align-items: center;
    gap: 0.75rem;
  }
  .cover img,
  .no-cover {
    width: 5rem;
    height: 5rem;
    flex: none;
    border-radius: var(--radius-lg);
    object-fit: cover;
    background: var(--muted);
  }
  .no-cover {
    display: grid;
    place-items: center;
    color: var(--muted-foreground);
  }
  .cover-actions {
    align-items: flex-start;
    gap: 0.375rem;
    min-width: 0;
  }
  .cover-actions input {
    max-width: 100%;
    font-size: 0.8125rem;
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
