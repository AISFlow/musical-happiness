<!--
  Notion-style page & container icon + cover banner (`page_appearances`).

  Quiet when unset (subtle hover actions with zero visual noise), and renders
  either one of 10 theme-token gradient presets or a refcounted uploaded raster
  cover image (`<= 5 MiB`) with vertical focal-point reposition (`0..=100%`).

  Where the page already has a row of its own above its title (a card's dialog),
  `offerWhenUnset` is off: nothing is drawn until there is a cover, so the dialog's
  layout does not move when the appearance arrives, and the host offers the cover's
  lines from its own menu through `coverMenu` (`cover-menu.ts`).

  The icon has one home: the board's, card's or page's own field, through
  `onIconChange`; the appearance's icon is written only where none is given.

  Where the row of the icon and of the offers is drawn whatever the appearance holds,
  its place is kept while the appearance loads, and by the host, as an `h-9` row, while
  this is fetched: a board or a page does not move down under the reader once it
  arrives. The row is as tall with an icon as with the offers alone.
-->
<script lang="ts">
  import './page-banner.css';

  import ImagePlusIcon from '@lucide/svelte/icons/image-plus';
  import MoveVerticalIcon from '@lucide/svelte/icons/move-vertical';
  import ShuffleIcon from '@lucide/svelte/icons/shuffle';
  import SmilePlusIcon from '@lucide/svelte/icons/smile-plus';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import UploadIcon from '@lucide/svelte/icons/upload';
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import {
    ACCEPTED_COVER_MIMES,
    COVER_PRESETS,
    type AppearanceTargetKind,
    type PageBannerHost,
  } from '$lib/logic/appearance.ts';
  import { randomEmoji } from '$lib/logic/random-emoji.ts';

  import { BannerState } from './banner-state.svelte.ts';
  import type { CoverMenu } from './cover-menu.ts';

  interface Props {
    host: PageBannerHost;
    workspaceId: string;
    targetKind: AppearanceTargetKind;
    targetId: string;
    editable: boolean;
    /** Manage emoji icon inside this banner (true for boards; false where title row already owns icon). */
    manageIcon?: boolean;
    icon?: string;
    onIconChange?: ((icon: string) => void) | undefined;
    /** Offer "add icon" and "add cover" while there is neither (off in a card's dialog). */
    offerWhenUnset?: boolean;
    class?: string;
  }

  let {
    host,
    workspaceId,
    targetKind,
    targetId,
    editable,
    manageIcon = true,
    icon,
    onIconChange,
    offerWhenUnset = true,
    class: className = '',
  }: Props = $props();

  // A new state for a new target only: a host made again for the same target (the card
  // or board it belongs to was updated) keeps what is shown, and any write under way.
  const target = $derived(`${workspaceId}/${targetKind}/${targetId}`);
  const banner = $derived(stateFor(target));

  function stateFor(_target: string): BannerState {
    return untrack(() => new BannerState(host, workspaceId, targetKind, targetId));
  }

  /** The cover as the host's own menu offers it: read where the menu is drawn, it follows. */
  export function coverMenu(): CoverMenu {
    const current = banner;
    return {
      state: current.loadFailed
        ? 'failed'
        : !current.loaded
          ? 'loading'
          : current.hasCover
            ? 'set'
            : 'none',
      add: () => void current.addDefaultCover(),
      remove: () => void current.removeCover(),
    };
  }
  const shownIcon = $derived(icon ?? banner.appearance?.icon ?? '');
  /** Whether the row is drawn whatever the appearance holds: its place is kept before. */
  const rowAlways = $derived((manageIcon && shownIcon !== '') || (editable && offerWhenUnset));

  function handleFileInput(event: Event & { currentTarget: HTMLInputElement }): void {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = '';
    if (file) void banner.handleFile(file);
  }

  function onBannerPointerDown(event: PointerEvent & { currentTarget: HTMLElement }): void {
    if (!banner.repositioning || !editable) return;
    if ((event.target as HTMLElement | null)?.closest('.page-banner-toolbar')) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.height <= 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    banner.dragStart = { y: event.clientY, pos: banner.draftPosition, height: rect.height };
  }

  function onBannerPointerMove(event: PointerEvent): void {
    if (!banner.repositioning || !banner.dragStart) return;
    const deltaPct = ((banner.dragStart.y - event.clientY) / banner.dragStart.height) * 100;
    banner.draftPosition = Math.max(0, Math.min(100, Math.round(banner.dragStart.pos + deltaPct)));
  }

  function onBannerPointerUp(): void {
    banner.dragStart = undefined;
  }

  function setEmoji(next: string): void {
    banner.iconMenuOpen = false;
    if (onIconChange) onIconChange(next);
    else void banner.applySave({ icon: next || null });
  }

  let root = $state<HTMLDivElement | null>(null);
  let changeCoverButton = $state<HTMLButtonElement | null>(null);
  let addCoverButton = $state<HTMLButtonElement | null>(null);
  let iconChipButton = $state<HTMLButtonElement | null>(null);

  function closeOpenMenuOnEscape(event: KeyboardEvent): void {
    if (event.key !== 'Escape' || isComposing(event)) return;
    if (!root || root.closest('[inert], [aria-hidden="true"]')) return;
    const target = event.target;
    if (!(target instanceof Node) || (!root.contains(target) && !target.contains(root))) return;
    if (banner.pickerOpen) {
      event.preventDefault();
      event.stopPropagation();
      banner.pickerOpen = false;
      const opener = changeCoverButton?.isConnected
        ? changeCoverButton
        : addCoverButton?.isConnected
          ? addCoverButton
          : null;
      opener?.focus({ preventScroll: true });
    } else if (banner.iconMenuOpen) {
      event.preventDefault();
      event.stopPropagation();
      banner.iconMenuOpen = false;
      if (iconChipButton?.isConnected) {
        iconChipButton.focus({ preventScroll: true });
      }
    }
  }

  $effect(() => {
    if (!banner.pickerOpen && !banner.iconMenuOpen) return;
    document.addEventListener('keydown', closeOpenMenuOnEscape, { capture: true });
    return () => {
      document.removeEventListener('keydown', closeOpenMenuOnEscape, { capture: true });
    };
  });
</script>

<div class="contents" {@attach () => banner.start()}>
  {#if banner.loadFailed}
    <p class={['banner-error', className]} role="alert" data-testid="banner-load-error">
      {m.banner_load_failed()}
    </p>
  {:else if !banner.loaded && rowAlways}
    <div class={['page-banner-root', className]} aria-hidden="true">
      <div class="banner-meta-row"></div>
    </div>
  {:else if banner.loaded && (banner.hasCover || rowAlways || banner.saveFailed)}
    <div bind:this={root} class={['page-banner-root', className]} data-testid="page-banner-header">
      {#if banner.hasCover && banner.appearance}
        {@const active = banner.appearance}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class={[
            'page-cover-banner',
            active.coverKind === 'gradient' && active.coverPreset && `preset-${active.coverPreset}`,
            banner.repositioning && 'is-repositioning',
          ]}
          data-testid="page-cover-banner"
          data-cover-kind={active.coverKind}
          data-cover-preset={active.coverPreset ?? undefined}
          onpointerdown={onBannerPointerDown}
          onpointermove={onBannerPointerMove}
          onpointerup={onBannerPointerUp}
          onpointercancel={onBannerPointerUp}
        >
          {#if active.coverKind === 'blob' && banner.blobUrl}
            <img
              src={banner.blobUrl}
              alt=""
              draggable="false"
              class="page-cover-img"
              data-testid="page-cover-image"
              style:object-position="50% {banner.shownPosition}%"
            />
          {/if}

          {#if editable}
            <div class="page-banner-toolbar">
              {#if banner.repositioning}
                <input
                  type="range"
                  min="0"
                  max="100"
                  step="1"
                  bind:value={banner.draftPosition}
                  aria-label={m.banner_position_label()}
                  data-testid="banner-position-slider"
                  class="banner-range"
                />
                <button
                  type="button"
                  class="banner-pill"
                  data-testid="banner-reposition-save"
                  onclick={() => void banner.finishReposition()}
                >
                  {m.banner_reposition_done()}
                </button>
              {:else}
                <button
                  bind:this={changeCoverButton}
                  type="button"
                  class="banner-pill"
                  aria-expanded={banner.pickerOpen}
                  data-testid="banner-change-cover"
                  onclick={() => {
                    banner.pickerOpen = !banner.pickerOpen;
                    if (banner.pickerOpen) banner.iconMenuOpen = false;
                  }}
                >
                  {m.banner_change_cover()}
                </button>
                {#if active.coverKind === 'blob'}
                  <button
                    type="button"
                    class="banner-pill"
                    data-testid="banner-reposition"
                    onclick={() => {
                      banner.startReposition();
                    }}
                  >
                    <MoveVerticalIcon class="size-3.5" aria-hidden="true" />
                    {m.banner_reposition()}
                  </button>
                {/if}
                <button
                  type="button"
                  class="banner-pill"
                  data-testid="banner-remove-cover"
                  onclick={() => void banner.removeCover()}
                >
                  <Trash2Icon class="size-3.5" aria-hidden="true" />
                  {m.banner_remove_cover()}
                </button>
              {/if}
            </div>
          {/if}
        </div>
      {/if}

      {#if editable && banner.pickerOpen}
        <div
          class="banner-picker"
          role="group"
          aria-label={m.banner_gradients_label()}
          data-testid="banner-cover-picker"
        >
          <div class="banner-swatches">
            {#each COVER_PRESETS as preset (preset)}
              <button
                type="button"
                class={[
                  'banner-swatch',
                  `preset-${preset}`,
                  banner.appearance?.coverKind === 'gradient' &&
                    banner.appearance.coverPreset === preset &&
                    'is-active',
                ]}
                aria-label="{m.banner_gradients_label()}: {preset}"
                aria-pressed={banner.appearance?.coverKind === 'gradient' &&
                  banner.appearance.coverPreset === preset}
                data-testid="banner-preset-{preset}"
                onclick={() => void banner.pickPreset(preset)}
              ></button>
            {/each}
          </div>
          <div class="banner-upload-row">
            <label class="banner-upload-btn" data-testid="banner-upload-button">
              <UploadIcon class="size-3.5" aria-hidden="true" />
              <span>{banner.uploading ? m.banner_uploading() : m.banner_upload_cover()}</span>
              <input
                type="file"
                accept={ACCEPTED_COVER_MIMES.join(',')}
                disabled={banner.uploading}
                aria-busy={banner.uploading ? 'true' : undefined}
                data-testid="banner-file-input"
                class="sr-only"
                onchange={handleFileInput}
              />
            </label>
            {#if banner.uploadFailed}
              <p class="banner-error" role="alert" data-testid="banner-upload-error">
                {banner.uploadError ?? m.banner_upload_failed()}
              </p>
            {/if}
          </div>
        </div>
      {/if}

      {#if banner.saveFailed}
        <p class="banner-error" role="alert" data-testid="banner-save-error">
          {banner.saveError ?? m.banner_save_failed()}
        </p>
      {/if}

      {#if (manageIcon && shownIcon !== '') || (editable && offerWhenUnset && (!banner.hasCover || (manageIcon && shownIcon === '')))}
        <div
          class={[
            'banner-meta-row',
            !banner.hasCover && !(manageIcon && shownIcon !== '') && 'is-idle',
          ]}
          data-testid="page-banner-actions"
        >
          {#if manageIcon && shownIcon !== ''}
            {#if editable}
              <div class="banner-icon-wrap">
                <button
                  bind:this={iconChipButton}
                  type="button"
                  class="banner-icon-chip"
                  aria-label={m.banner_icon_label()}
                  aria-expanded={banner.iconMenuOpen}
                  data-testid="banner-icon-chip"
                  onclick={() => {
                    banner.iconMenuOpen = !banner.iconMenuOpen;
                    if (banner.iconMenuOpen) banner.pickerOpen = false;
                  }}
                >
                  <span aria-hidden="true">{shownIcon}</span>
                </button>
                {#if banner.iconMenuOpen}
                  <div class="banner-icon-menu" role="group" aria-label={m.banner_icon_label()}>
                    <button
                      type="button"
                      class="banner-quiet-btn"
                      data-testid="banner-random-icon"
                      onclick={() => {
                        setEmoji(randomEmoji());
                      }}
                    >
                      <ShuffleIcon class="size-3.5" aria-hidden="true" />
                      {m.banner_random_icon()}
                    </button>
                    <button
                      type="button"
                      class="banner-quiet-btn"
                      data-testid="banner-remove-icon"
                      onclick={() => {
                        setEmoji('');
                      }}
                    >
                      <Trash2Icon class="size-3.5" aria-hidden="true" />
                      {m.banner_remove_icon()}
                    </button>
                  </div>
                {/if}
              </div>
            {:else}
              <span class="banner-icon-chip" data-testid="banner-icon-chip">
                <span aria-hidden="true">{shownIcon}</span>
              </span>
            {/if}
          {/if}

          {#if editable}
            {#if manageIcon && shownIcon === ''}
              <button
                type="button"
                class="banner-quiet-btn"
                data-testid="banner-add-icon"
                onclick={() => {
                  setEmoji(randomEmoji());
                }}
              >
                <SmilePlusIcon class="size-3.5" aria-hidden="true" />
                {m.banner_add_icon()}
              </button>
            {/if}
            {#if !banner.hasCover}
              <button
                bind:this={addCoverButton}
                type="button"
                class="banner-quiet-btn"
                data-testid="banner-add-cover"
                onclick={() => void banner.addDefaultCover()}
              >
                <ImagePlusIcon class="size-3.5" aria-hidden="true" />
                {m.banner_add_cover()}
              </button>
            {/if}
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</div>
