<!--
  One column of the board: a heading (ColumnHeading.svelte), the limit its
  reader gave it (CardLimit.svelte) and a scrollable card list.
  Dragged by its heading (scope "column", lib/drag); cards stay hidden in the
  DOM while dragged so touch events keep firing. Long columns window their
  cards (column-window.ts), keeping `aria-posinset` and `data-drag-at` intact.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import { untrack } from 'svelte';

  import CardFace from '$lib/components/card-face/CardFace.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardGroup } from '$lib/logic/group.ts';
  import { keptList } from '$lib/logic/kept-list.ts';
  import type { Card, PropertyTemplate } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';

  import { badgesOf, changeOption, type FaceContext } from './board-data.ts';
  import { cardLimitOf, limitKey, setCardLimit, type LimitedColumn } from './card-limits.ts';
  import CardLimit from './CardLimit.svelte';
  import ColumnHeading from './ColumnHeading.svelte';
  import ColumnMenu from './ColumnMenu.svelte';
  import {
    cardsBetween,
    contentHeight,
    drawnRuns,
    guessHeight,
    heightsOf,
    piecesOf,
    topsOf,
    watchColumnViewport,
    WINDOW_FROM,
  } from './column-window.ts';
  import type { Activation } from '../selection.svelte.ts';
  import { bandFor } from '../table/table-window.ts';
  import { WindowHeights } from '../window-heights.ts';

  import { columnIdOf, type MoveTarget } from './kanban.ts';
  import KanbanCard from './KanbanCard.svelte';

  interface Props {
    board: BoardStore;
    /** View id: another view may reuse this column with different card shapes. */
    viewId: string;
    groupBy: PropertyTemplate;
    group: BoardGroup;
    name: string;
    panelId: string;
    drawnAt: number;
    face: FaceContext;
    editable: boolean;
    settable: boolean;
    isOption: boolean;
    canStep: { left: boolean; right: boolean } | undefined;
    noValueName: string;
    columns: readonly MoveTarget[];
    cardHref: (cardId: string) => string;
    draggedIds: readonly string[];
    /** Gap index among staying cards; -1 for no gap. */
    gapAt: number;
    gapHeight: number;
    /** Card carried by keyboard drag, rendered in the gap. */
    carried: Card | undefined;
    carriedCount: number;
    selectedIds: readonly string[];
    /** The card the arrow keys go to (board-keys.svelte.ts): drawn, if it is one of this column. */
    wantedId: string | undefined;
    /** Hidden while dragged by pointer so touch events keep targeting it. */
    hidden: boolean;
    /** Carried by keyboard drag: heading stands in and holds focus. */
    lifted: boolean;
    renaming: boolean;
    cardHelpId: string;
    columnHelpId: string;
    onActivate: (cardId: string, how: Activation) => void;
    onSelect: ((cardId: string) => void) | undefined;
    onMove: (cardIds: readonly string[], optionId: string) => void;
    onAddCard: (optionId: string) => void;
    onHide: (optionId: string) => void;
    onStep: (optionId: string, step: -1 | 1) => void;
    onRenaming: (optionId: string | undefined) => void;
  }

  let {
    board,
    viewId,
    groupBy,
    group,
    name,
    panelId,
    drawnAt,
    face,
    editable,
    settable,
    isOption,
    canStep,
    noValueName,
    columns,
    cardHref,
    draggedIds,
    gapAt,
    gapHeight,
    carried,
    carriedCount,
    selectedIds,
    wantedId,
    hidden,
    lifted,
    renaming,
    cardHelpId,
    columnHelpId,
    onActivate,
    onSelect,
    onMove,
    onAddCard,
    onHide,
    onStep,
    onRenaming,
  }: Props = $props();

  const option = $derived(group.option);
  /** A column that is an option: the column of cards without a value is not one. */
  const named = $derived(isOption && option.id !== '');
  const orderable = $derived(canStep !== undefined);

  const GAP_KEY = ' gap';
  const NO_COLUMNS: readonly MoveTarget[] = [];

  // Scoped reads keep list recomputation tied to this column's gap and dragged ids.
  const gap = $derived(gapAt);
  const dragged = $derived(draggedIds);
  const away = $derived(new Set(dragged));
  const chosen = $derived(new Set(selectedIds));

  // ------------------------------------------------------------- window

  /** The board groups its cards anew for a change to any: only a change to one of these counts here. */
  const cards = $derived.by(keptList(() => group.cards));
  const windowed = $derived(cards.length > WINDOW_FROM);
  let list = $state<HTMLElement | null>(null);
  /** The part of the list drawn. It follows `scrolled` at the scroll event, every half screen. */
  let band = $state.raw(bandFor(undefined, 0, 0));
  /** Immediate scroll position. */
  let scrolled = 0;
  let atEnd = false;
  let focusId = $state<string | undefined>(undefined);
  const isAtEnd = (el: HTMLElement): boolean =>
    el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
  const watchViewport = watchColumnViewport((height) => {
    // Not followed: read as the box is attached, it would attach the box anew at every move.
    band = bandFor(
      untrack(() => band),
      scrolled,
      height,
    );
  });
  const cardHeights = new WindowHeights(
    (cardId) => guesses?.get(cardId),
    () => {
      if ((atEnd || carriedAtEnd) && list) list.scrollTop = list.scrollHeight;
      scrolled = list?.scrollTop ?? scrolled;
    },
  );

  const templates = $derived(face.templates);
  const shownProperties = $derived(face.shownProperties);
  const shownTemplates = $derived(face.shownTemplates);
  const heightKey = $derived(`${viewId}\u0000${shownProperties.join('\u0000')}`);
  let lastHeightKey = untrack(() => heightKey);
  $effect(() => {
    const next = heightKey;
    if (next === lastHeightKey) return;
    lastHeightKey = next;
    untrack(() => {
      cardHeights.clear();
    });
  });

  const staying = $derived(
    dragged.length === 0 ? cards : cards.filter((card) => !away.has(card.id)),
  );
  const carriedAtEnd = $derived(gap === staying.length && carried !== undefined);
  const guesses = $derived(
    windowed
      ? new Map(
          cards.map((card) => [
            card.id,
            guessHeight(card, { templates, shownProperties, shownTemplates }),
          ]),
        )
      : undefined,
  );
  // Blanks and extent follow measured heights immediately; drawn runs update a frame later.
  const heights = $derived(guesses ? heightsOf(staying, cardHeights.readerNow(), guesses) : []);
  const tops = $derived(topsOf(guesses ? heightsOf(staying, cardHeights.reader(), guesses) : []));
  const extent = $derived(contentHeight(topsOf(heights), gap, gapHeight));
  const atOf = $derived(windowed ? new Map(staying.map((card, at) => [card.id, at])) : undefined);
  let openedLast: string | undefined;
  $effect(() => {
    const cardId = board.openCard?.cardId;
    if (cardId !== undefined) openedLast = cardId;
  });
  const opened = $derived(board.openCard?.cardId ?? openedLast);

  const pieces = $derived.by(() => {
    if (!atOf) return piecesOf(cards, dragged, gap, undefined, heights);
    const inSight = cardsBetween(tops, band.from, band.to, gap, gapHeight);
    const pin = (cardId: string | undefined): number =>
      cardId === undefined ? -1 : (atOf.get(cardId) ?? -1);
    const runs = drawnRuns(staying.length, inSight, [
      pin(focusId),
      gap,
      pin(opened),
      pin(wantedId),
    ]);
    return piecesOf(cards, dragged, gap, runs, heights);
  });

  // Restore scroll when a column is reordered or shown again after pointer drag.
  $effect(() => {
    if (drawnAt < 0 || panelId === '' || hidden || !list) return;
    if (list.scrollTop !== scrolled) list.scrollTop = scrolled;
  });

  // Keep a reader pinned to the end (or carrying at the end) when extent changes as cards measure.
  $effect(() => {
    if (!windowed || !list || extent <= 0) return;
    if (carriedAtEnd || (atEnd && (isAtEnd(list) || Math.abs(list.scrollTop - scrolled) <= 2))) {
      list.scrollTop = list.scrollHeight;
      scrolled = list.scrollTop;
      atEnd = true;
    } else if (atEnd) {
      atEnd = false;
    }
  });

  function onFocusIn(event: FocusEvent): void {
    const target = event.target;
    if (!(target instanceof Element)) return;
    if (list) atEnd = isAtEnd(list);
    const cardId =
      target
        .closest('[role="listitem"]')
        ?.querySelector('[data-card]')
        ?.getAttribute('data-card') ??
      target.closest('[data-drag-carried]')?.getAttribute('data-drag-carried');
    if (cardId) focusId = cardId;
  }

  const targetsOf = (cardId: string): readonly string[] =>
    chosen.has(cardId) ? selectedIds : [cardId];
  /** The other columns, and this one marked as where the card is. */
  const moveTargets = $derived(
    columns.map((column) => ({ ...column, current: column.optionId === option.id })),
  );

  // ----------------------------------------------------------- card limit

  const limited = $derived<LimitedColumn>({
    reader: board.workspace.me?.id,
    viewId,
    propertyId: groupBy.id,
    optionId: option.id,
  });
  const limit = $derived(cardLimitOf(limited));
  const limitedKey = $derived(limitKey(limited));
  /** The field of the limit is open; closed as another column takes the place of this one. */
  let limitOpen = $derived(limitedKey === '');
</script>

<section
  id={panelId}
  data-panel
  data-drag-item={orderable ? columnIdOf(option.id) : undefined}
  data-drag-scope={orderable ? 'column' : undefined}
  data-column={option.id}
  aria-labelledby="{panelId}-name"
  class={[
    'flex max-h-full w-full max-w-sm shrink-0 snap-center flex-col rounded-lg bg-muted @columns/pane:w-64 @columns/pane:max-w-none @columns/pane:snap-align-none @header/pane:w-68',
    hidden && 'hidden',
    lifted && 'ring-2 ring-ring',
  ]}
>
  <header class="flex min-h-10 shrink-0 items-center gap-0.5 pt-1 pr-1 pl-1 roomy:min-h-12">
    <ColumnHeading
      {option}
      {name}
      {named}
      count={limit === undefined ? cards.length : undefined}
      nameId="{panelId}-name"
      {orderable}
      {lifted}
      {renaming}
      helpId={columnHelpId}
      onRenamed={(label: string | undefined) => {
        onRenaming(undefined);
        if (label !== undefined) void changeOption(board, groupBy.id, option.id, { label });
      }}
    />
    <CardLimit
      {name}
      count={cards.length}
      {limit}
      bind:open={limitOpen}
      onSet={(next: number | undefined) => {
        setCardLimit(limited, next);
      }}
    />
    {#if editable}
      {#if settable}
        <IconButton
          label={m.kanban_new_card_in({ name })}
          data-column-add={option.id}
          class="shrink-0 text-muted-foreground"
          onclick={() => {
            onAddCard(option.id);
          }}
        >
          <PlusIcon aria-hidden="true" />
        </IconButton>
      {/if}
      <ColumnMenu
        {board}
        {groupBy}
        {option}
        {name}
        isOption={named}
        {canStep}
        {noValueName}
        onHide={() => {
          onHide(option.id);
        }}
        onStep={(step: -1 | 1) => {
          onStep(option.id, step);
        }}
        onRename={() => {
          onRenaming(option.id);
        }}
        onLimit={() => {
          limitOpen = true;
        }}
      />
    {/if}
  </header>

  <div
    bind:this={list}
    role="list"
    aria-labelledby="{panelId}-name"
    data-drag-list={columnIdOf(option.id)}
    data-drag-scroll="y"
    data-column-cards={option.id}
    class={[
      'relative flex min-h-12 flex-col gap-2 overflow-y-auto overscroll-y-contain p-2 pb-[max(0.5rem,calc(var(--fab-room,0px)+var(--bulk-room,0px)))]',
      windowed && '[overflow-anchor:none]',
    ]}
    onscroll={(event) => {
      const el = event.currentTarget;
      scrolled = el.scrollTop;
      band = bandFor(band, scrolled, el.clientHeight);
      atEnd = isAtEnd(el);
    }}
    onfocusin={onFocusIn}
    {@attach watchViewport}
    {@attach cardHeights.watch}
  >
    {#if windowed}
      <!-- Full-column height spacer so scrolling keeps its height while the window moves. -->
      <div
        aria-hidden="true"
        class="pointer-events-none absolute top-0 left-0 w-px"
        style:height="{extent}px"
      ></div>
    {/if}
    {#each pieces as entry (entry.kind === 'card' ? entry.card.id : entry.kind === 'gap' ? GAP_KEY : ` blank ${entry.key}`)}
      {#if entry.kind === 'card'}
        <KanbanCard
          {board}
          card={entry.card}
          {face}
          {cardHref}
          at={entry.at}
          position={entry.position}
          count={cards.length}
          measure={windowed ? cardHeights.measure : undefined}
          dragged={away.has(entry.card.id)}
          selected={chosen.has(entry.card.id)}
          {targetsOf}
          columns={settable ? moveTargets : NO_COLUMNS}
          describedBy={editable ? cardHelpId : undefined}
          {onActivate}
          {onSelect}
          {onMove}
        />
      {:else if entry.kind === 'blank'}
        <!-- An empty blank at an end takes back the room between it and the cards. -->
        <div
          data-column-blank
          aria-hidden="true"
          class={[
            'shrink-0',
            entry.cards === 0 && entry.key === 'start' && '-mb-2',
            entry.cards === 0 && entry.key === 'end' && '-mt-2',
          ]}
          style:height="{entry.height}px"
        ></div>
      {:else if carried}
        {@const badges = badgesOf(carried)}
        <div
          role="listitem"
          data-drag-carried={carried.id}
          tabindex="-1"
          aria-describedby={cardHelpId}
          class="shrink-0 rounded-md outline-none select-none"
        >
          <CardFace
            card={carried}
            templates={face.templates}
            dueDatePropertyId={face.dueDatePropertyId}
            resolvedDueId={face.dueDateId}
            shownProperties={face.shownProperties}
            shownTemplates={face.shownTemplates}
            hasBody={badges.hasBody}
            tasksTotal={badges.tasksTotal}
            tasksDone={badges.tasksDone}
            locale={face.locale}
            regional={face.regional}
            users={face.users}
            lifted
            count={carriedCount}
          />
        </div>
      {:else}
        <div
          data-drag-gap
          aria-hidden="true"
          class="shrink-0 rounded-md border-2 border-dashed border-input-border"
          style:height="{gapHeight}px"
        ></div>
      {/if}
    {/each}
  </div>
  {#if editable && settable}
    <button
      type="button"
      data-column-new={option.id}
      class="mx-2 mb-2 flex min-h-8 shrink-0 items-center gap-1.5 rounded-md px-2 text-left text-sm text-muted-foreground hover:bg-background/60 roomy:min-h-touch"
      onclick={() => {
        onAddCard(option.id);
      }}
    >
      {m['BoardComponent.new']()}
      <span class="sr-only">: {name}</span>
    </button>
  {/if}
</section>
