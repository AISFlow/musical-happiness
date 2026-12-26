<!--
  The strip under the header of a view: the quick filters, which narrow it for
  the reader alone (QuickFilters.svelte), and then what its own filter narrows it
  by (FilterChips.svelte). One line that scrolls sideways where it does not
  fit, and no strip where there is neither.

  What came of a copy asked for in "…" is said here too, over the top of the
  page for a while: the menu it was asked for in is closed by then.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { pane } from '$lib/layout/room.svelte.ts';
  import { offeredQuickFilters } from '$lib/logic/quick-filter.ts';
  import { userDisplayName } from '$lib/logic/users.ts';
  import { filterNarrows } from '$lib/logic/view-filter.ts';
  import type { BoardView, FilterGroup } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';

  import { filterEntries } from './filter-edit.ts';
  import { filterText, type FilterReader } from './filter-text.ts';
  import FilterChips, { type FilterChip } from './FilterChips.svelte';
  import QuickFilters from './QuickFilters.svelte';

  interface Props {
    board: BoardStore;
    view: BoardView;
    /** What came of the last copy, while it is said. */
    copySaid: string;
    /** Puts the focus on the tool of the filter: the last of its chips went. */
    onFilterEmptied: () => void;
  }

  let { board, view, copySaid, onFilterEmptied }: Props = $props();

  /** A public link's reader has an empty identifier: nobody is signed in. */
  const meId = $derived(board.workspace.me?.id || undefined);
  const offered = $derived(offeredQuickFilters(board.board, meId));

  const reader = $derived<FilterReader>({
    templates: board.board?.cardProperties ?? [],
    doneWhen: board.board?.doneWhen,
    locale: board.workspace.locale,
    timeZone: board.workspace.regional.timeZone,
    personName: (userId: string) => {
      const user = board.workspace.user(userId);
      return user ? userDisplayName(user) : m['centerPanel.unknown-user']();
    },
  });
  const chips = $derived.by<FilterChip[]>(() => {
    const { filter } = view.fields;
    // Where any one condition is enough, one still without a value lets every card through.
    if (!filterNarrows(filter, reader)) return [];
    return filterEntries(filter).flatMap((entry) => {
      if (entry.kind === 'kept') return [];
      const text = filterText(entry.kind === 'clause' ? entry.clause : entry.group, reader);
      return text === undefined ? [] : [{ entry, text }];
    });
  });
</script>

{#if offered.length > 0 || chips.length > 0}
  <div
    data-testid="header-strip"
    class={[
      'strip flex shrink-0 [scrollbar-width:none] items-center gap-1.5 overflow-x-auto overscroll-x-contain border-b py-1.5',
      pane.row ? 'px-4' : 'px-1.5',
    ]}
  >
    {#if offered.length > 0}
      <QuickFilters {board} {meId} {offered} />
    {/if}
    {#if offered.length > 0 && chips.length > 0}
      <span aria-hidden="true" class="mx-1 h-5 w-px shrink-0 bg-border"></span>
    {/if}
    {#if chips.length > 0}
      <FilterChips
        filter={view.fields.filter}
        {chips}
        canEdit={board.canEdit}
        onChange={(filter: FilterGroup) => {
          void board.setViewFields(view.id, { filter }, 'filter');
        }}
        onEmptied={onFilterEmptied}
      />
    {/if}
  </div>
{/if}

<div
  class="pointer-events-none fixed inset-x-0 top-[calc(var(--safe-top)+0.5rem)] z-60 flex justify-center px-3"
>
  <p
    role="status"
    data-testid="copy-status"
    class={copySaid
      ? 'rounded-full bg-foreground px-3 py-1 text-center text-sm font-medium text-background shadow-lg'
      : 'sr-only'}
  >
    {copySaid}
  </p>
</div>

<style>
  /* Paper shows the cards; what narrows them is a set of buttons. */
  @media print {
    .strip {
      display: none;
    }
  }
</style>
