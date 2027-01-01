<!--
  The list of the reader's work, of which only the rows in sight and a few around them are in
  the page, however many there are. It scrolls with the page around it (`scroller`), `above`
  being the height of what is over it there; each row is measured once drawn, as a
  wide page's take one line and a phone's two or three.
-->
<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DisplayContext } from '$lib/logic/format.ts';
  import type { WorkEntry } from '$lib/logic/my-work-list.ts';
  import type { WorkReader } from '$lib/logic/my-work.ts';

  import type { WorkActions } from './my-work-actions-of.ts';
  import { groupName, LENS_NAMES } from './my-work-texts.ts';
  import MyWorkRow from './MyWorkRow.svelte';

  interface Props {
    entries: readonly WorkEntry[];
    lens: keyof typeof LENS_NAMES;
    scroller: HTMLElement | undefined;
    above: number;
    reader: WorkReader;
    context: DisplayContext;
    saving: ReadonlySet<string>;
    /** Cards that wait for their turn at the reader's plan of today. */
    planningIds: ReadonlySet<string>;
    /** Cards are being changed together. */
    busy: boolean;
    isChosen: (cardId: string) => boolean;
    isPlanned: (cardId: string) => boolean;
    actions: WorkActions;
  }

  let {
    entries,
    lens,
    scroller,
    above,
    reader,
    context,
    saving,
    planningIds,
    busy,
    isChosen,
    isPlanned,
    actions,
  }: Props = $props();

  /** Pixels a row is taken to be until it is measured: between a wide screen's 49 and a phone's 118. */
  const ROW = 76;

  const virtualizer = createVirtualizer<HTMLElement, HTMLLIElement>({
    count: 0,
    getScrollElement: () => scroller ?? null,
    estimateSize: () => ROW,
    overscan: 8,
  });

  $effect(() => {
    const shown = entries;
    const options = {
      count: shown.length,
      scrollMargin: above,
      getItemKey: (index: number) => shown[index]?.key ?? index,
      getScrollElement: () => scroller ?? null,
    };
    // Setting them tells the store, which is not to run this again.
    untrack(() => {
      $virtualizer.setOptions(options);
    });
  });

  /** Has a row measured while it is in the page: the library is told of one gone, or it keeps it. */
  function measured(row: HTMLLIElement): () => void {
    const measuring = untrack(() => $virtualizer);
    measuring.measureElement(row);
    return () => {
      measuring.measureElement(null);
    };
  }
</script>

<ul
  class="list"
  aria-label={LENS_NAMES[lens]()}
  data-testid="my-work-list"
  style:height="{$virtualizer.getTotalSize()}px"
>
  {#each $virtualizer.getVirtualItems() as row (row.key)}
    {@const entry = entries[row.index]}
    {#if entry}
      <li
        data-index={row.index}
        aria-setsize={entries.length}
        aria-posinset={row.index + 1}
        style:transform="translateY({row.start - above}px)"
        {@attach measured}
      >
        {#if entry.kind === 'group'}
          <h2 class="group" data-testid="my-work-group">
            <span class="truncate">{groupName(entry.of)}</span>
            <span class="count">{m.my_work_count({ count: entry.count })}</span>
          </h2>
        {:else}
          <MyWorkRow
            item={entry.item}
            {reader}
            {context}
            saving={saving.has(entry.item.card.id)}
            chosen={isChosen(entry.item.card.id)}
            {busy}
            planned={isPlanned(entry.item.card.id)}
            planning={planningIds.has(entry.item.card.id)}
            {actions}
          />
        {/if}
      </li>
    {/if}
  {/each}
</ul>

<style>
  .list {
    position: relative;
    container: work / inline-size;
  }

  li {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
  }

  .group {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    padding: 1rem 0.75rem 0.375rem;
    border-bottom: 1px solid var(--border);
    font-size: 0.8125rem;
    font-weight: 600;
  }

  .count {
    flex: none;
    color: var(--muted-foreground);
    font-weight: 400;
  }
</style>
