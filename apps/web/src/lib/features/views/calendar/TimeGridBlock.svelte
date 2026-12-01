<!--
  One timed card block placed inside a day column of `TimeGrid.svelte`.
  Supports opening the card on click, quiet card menu for date/time changes,
  and a bottom resize handle when editable.
-->
<script lang="ts">
  import CardNumber from '$lib/components/card-number/CardNumber.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDay } from '$lib/logic/format.ts';
  import type { Card } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/index.ts';

  import CardMenu from './CardMenu.svelte';
  import type { Placed } from './placed.ts';
  import { formatMinuteLabel } from './time-grid-format.ts';
  import type { TimedBlock } from './time-grid-layout.ts';

  interface Props {
    card: Card;
    block: TimedBlock;
    placed: Placed;
    board: BoardStore;
    editable: boolean;
    dragged: boolean;
    href: string;
    describedBy?: string;
    onopen: (cardId: string) => void;
    onChangeDate?: (cardId: string, host: HTMLElement | undefined) => void;
  }

  let {
    card,
    block,
    placed,
    board,
    editable,
    dragged,
    href,
    describedBy,
    onopen,
    onChangeDate,
  }: Props = $props();

  let host: HTMLElement | undefined;

  function attachHost(element: HTMLElement): () => void {
    host = element;
    return () => {
      host = undefined;
    };
  }

  const locale = $derived(placed.locale);
  const hourCycle = $derived(placed.regional.hourCycle);
  const heightPx = $derived(Math.max(20, block.endMin - block.startMin));
  const compact = $derived(heightPx < 36);
  const title = $derived(placed.title(card));
  const rangeText = $derived(
    m.calendar_timegrid_range({
      start: formatMinuteLabel(block.startMin, locale, hourCycle),
      end: formatMinuteLabel(block.endMin, locale, hourCycle),
    }),
  );
  const ariaLabel = $derived(
    m.calendar_card_days({
      title: m.calendar_time_title({ time: rangeText, title: placed.saidTitle(card) }),
      days: displayDay(block.date, locale),
    }),
  );

  function handleOpen(event: MouseEvent): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onopen(card.id);
  }
</script>

<div
  {@attach attachHost}
  data-time-block={card.id}
  data-card={card.id}
  data-start-min={block.startMin}
  data-end-min={block.endMin}
  data-col={block.column}
  data-cols={block.columnCount}
  data-col-span={block.colSpan}
  class={[
    'group/card group/block absolute z-10 flex min-w-0 flex-col overflow-hidden rounded-sm border-l-2 border-primary bg-option-blue text-xs text-foreground shadow-xs ring-1 ring-border',
    dragged && 'opacity-40',
    editable && 'cursor-grab active:cursor-grabbing',
    block.continuesBefore && 'rounded-t-none border-t border-dashed border-t-primary/50',
    block.continuesAfter && 'rounded-b-none border-b border-dashed border-b-primary/50',
  ]}
  style:top="{block.startMin}px"
  style:height="{heightPx}px"
  style:left="calc({(block.column / block.columnCount) * 100}% + 2px)"
  style:width="calc({(block.colSpan / block.columnCount) * 100}% - 4px)"
>
  <div class="flex min-h-0 flex-1 items-start gap-0.5">
    <a
      {href}
      aria-label={ariaLabel}
      class="flex h-full min-w-0 flex-1 flex-col overflow-hidden px-1.5 py-0.5 outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
      onclick={handleOpen}
    >
      <span class="flex min-w-0 items-center gap-1 leading-tight font-medium">
        <CardNumber number={card.number} />
        <span class="truncate">{title}</span>
      </span>
      {#if !compact}
        <span class="truncate text-[0.6875rem] leading-tight text-muted-foreground tabular-nums">
          {rangeText}
        </span>
      {/if}
    </a>
    {#if editable && onChangeDate}
      <span class="absolute top-0.5 right-0.5 z-20">
        <CardMenu
          {board}
          {card}
          {title}
          dated={true}
          quiet={true}
          onChangeDate={(id: string) => {
            onChangeDate(id, host);
          }}
          {describedBy}
        />
      </span>
    {/if}
  </div>
  {#if editable && !block.continuesAfter}
    <div
      data-time-resize={card.id}
      role="separator"
      aria-orientation="horizontal"
      aria-label={m.calendar_timegrid_resize({ title })}
      class="absolute inset-x-0 bottom-0 z-20 flex h-2.5 cursor-ns-resize items-end justify-center pb-0.5 roomy:h-3.5"
    >
      <span
        aria-hidden="true"
        class="h-0.5 w-6 rounded-full bg-foreground/50 opacity-0 group-hover/block:opacity-100 roomy:opacity-60"
      ></span>
    </div>
  {/if}
</div>
