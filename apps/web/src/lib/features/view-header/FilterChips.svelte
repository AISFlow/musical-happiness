<!--
  What the view is narrowed by, a chip a condition or group of conditions of
  its filter (filter-text.ts has their words), beside the quick filters in the
  strip under the header (HeaderStrip.svelte). What narrows nothing, such as a
  condition still without a value, has no chip.

  An editor takes one out with its ✕, or all of them with "Clear all": the
  view's own filter changes, for everyone who opens it, in one step of undo. The
  focus then goes to the chip that took the place of the one that went, or, with
  none left, where `onEmptied` puts it. Any other reader sees the chips and
  changes nothing.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FilterGroup } from '$lib/logic/wire.ts';

  import {
    nodeAt,
    pathKey,
    removeClause,
    removeGroup,
    type ClauseEntry,
    type GroupEntry,
  } from './filter-edit.ts';

  export interface FilterChip {
    entry: ClauseEntry | GroupEntry;
    text: string;
  }

  interface Props {
    filter: FilterGroup;
    /** The parts of `filter` that narrow the view. */
    chips: readonly FilterChip[];
    canEdit: boolean;
    onChange: (filter: FilterGroup) => void;
    /** Puts the focus somewhere once the last chip went. */
    onEmptied: () => void;
  }

  let { filter, chips, canEdit, onChange, onEmptied }: Props = $props();

  let group = $state<HTMLElement | null>(null);

  /** Stores the filter without what was at `place` among the chips. */
  async function change(next: FilterGroup, place: number): Promise<void> {
    if (next === filter) return;
    onChange(next);
    await tick();
    const left = group?.querySelectorAll<HTMLElement>('[data-filter-clear]') ?? [];
    const target = left[Math.min(place, left.length - 1)];
    if (target) target.focus();
    else onEmptied();
  }

  function remove({ entry }: FilterChip, place: number): void {
    const part = entry.kind === 'clause' ? entry.clause : entry.group;
    // Somebody else changed the filter meanwhile: a place in it is not an identity.
    if (nodeAt(filter, entry.path) !== part) return;
    const without = entry.kind === 'clause' ? removeClause : removeGroup;
    void change(without(filter, entry.path), place);
  }
</script>

<div
  bind:this={group}
  role="group"
  aria-label={m.view_filter_chips()}
  data-testid="filter-chips"
  class="flex shrink-0 items-center gap-1.5"
>
  {#if filter.operation === 'or' && chips.length > 1}
    <span class="shrink-0 text-sm text-muted-foreground">{m.view_filter_any()}</span>
  {/if}
  {#each chips as chip, place (pathKey(chip.entry.path))}
    <span
      data-filter-chip
      class={[
        'flex h-7 shrink-0 items-center gap-1 rounded-full border border-input-border pl-3 text-sm roomy:h-touch roomy:text-base',
        canEdit ? 'pr-0.5' : 'pr-3',
      ]}
    >
      <span class="max-w-64 truncate" title={chip.text}>{chip.text}</span>
      {#if canEdit}
        <button
          type="button"
          data-filter-clear
          aria-label={m.view_filter_clear({ filter: chip.text })}
          title={m.view_filter_clear({ filter: chip.text })}
          class="inline-flex size-6 shrink-0 items-center justify-center rounded-full text-muted-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring roomy:size-touch"
          onclick={() => {
            remove(chip, place);
          }}
        >
          <XIcon class="size-4" aria-hidden="true" />
        </button>
      {/if}
    </span>
  {/each}
  {#if canEdit}
    <button
      type="button"
      data-filter-clear-all
      class="h-7 shrink-0 rounded-full px-2.5 text-sm whitespace-nowrap text-muted-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring roomy:h-touch roomy:px-3 roomy:text-base"
      onclick={() => {
        void change({ ...filter, filters: [] }, 0);
      }}
    >
      {m.view_filter_clear_all()}
    </button>
  {/if}
</div>
