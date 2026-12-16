<!--
  One column of the board: a heading and a scrollable card list.
  Dragged by its heading (scope "column", lib/drag); cards stay hidden in the
  DOM while dragged so touch events keep firing. Long columns window their
  cards (column-window.ts), keeping `aria-posinset` and `data-drag-at` intact.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import { tick, untrack } from 'svelte';

  import CardFace from '$lib/components/card-face/CardFace.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { isComposing } from '$lib/keys.ts';
  import OptionChip from '$lib/components/option-chip/OptionChip.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BoardGroup } from '$lib/logic/group.ts';
  import type { Card, PropertyTemplate } from '$lib/logic/wire.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import { Input } from '$lib/ui/input/index.js';

  import { badgesOf, changeOption, type FaceContext } from './board-data.ts';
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

  const windowed = $derived(group.cards.length > WINDOW_FROM);
  let list = $state<HTMLElement | null>(null);
  let scrollTop = $state(0);
  /** Immediate scroll position; `scrollTop` follows at the scroll event. */
  let scrolled = 0;
  let atEnd = false;
  let viewHeight = $state(0);
  let focusId = $state<string | undefined>(undefined);
  const isAtEnd = (el: HTMLElement): boolean =>
    el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
  const watchViewport = watchColumnViewport((height) => {
    viewHeight = height;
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
    dragged.length === 0 ? group.cards : group.cards.filter((card) => !away.has(card.id)),
  );
  const carriedAtEnd = $derived(gap === staying.length && carried !== undefined);
  const guesses = $derived(
    windowed
      ? new Map(
          group.cards.map((card) => [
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
    if (!atOf) return piecesOf(group.cards, dragged, gap, undefined, heights);
    const screen = viewHeight || 800;
    const inSight = cardsBetween(tops, scrollTop - screen, scrollTop + 2 * screen, gap, gapHeight);
    const pin = (cardId: string | undefined): number =>
      cardId === undefined ? -1 : (atOf.get(cardId) ?? -1);
    const runs = drawnRuns(staying.length, inSight, [pin(focusId), gap, pin(opened)]);
    return piecesOf(group.cards, dragged, gap, runs, heights);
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

  // ------------------------------------------------------------- renaming

  let draft = $state('');
  let field = $state<HTMLInputElement | null>(null);
  let heading = $state<HTMLElement | null>(null);

  $effect(() => {
    if (!renaming) return;
    draft = option.label;
    void tick().then(() => {
      field?.focus();
      field?.select();
    });
  });

  async function endRename(save: boolean): Promise<void> {
    if (!renaming) return;
    const text = draft.trim();
    onRenaming(undefined);
    if (save && text !== '' && text !== option.label) {
      void changeOption(board, groupBy.id, option.id, { label: text });
    }
    await tick();
    heading?.focus();
  }
</script>

{#snippet label()}
  <h2 id="{panelId}-name" class="flex min-w-0 items-center text-sm font-medium">
    {#if named}
      <OptionChip name={option.label} color={option.color} />
    {:else}
      <span class="truncate" title={name}>{name}</span>
    {/if}
  </h2>
  <span class="shrink-0 text-xs text-muted-foreground" data-column-count>
    <span aria-hidden="true">{group.cards.length}</span>
    <span class="sr-only">{m.kanban_card_count({ count: group.cards.length })}</span>
  </span>
{/snippet}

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
    {#if renaming}
      <Input
        bind:ref={field}
        bind:value={draft}
        aria-label={m.kanban_group_name()}
        autocomplete="off"
        enterkeyhint="done"
        class="mx-1 h-8 min-w-0 flex-1 bg-background roomy:h-10 roomy:text-base"
        onblur={() => void endRename(true)}
        onkeydown={(event: KeyboardEvent) => {
          if (isComposing(event)) return;
          if (event.key === 'Enter') {
            event.preventDefault();
            void endRename(true);
          } else if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            void endRename(false);
          }
        }}
      />
    {:else if orderable}
      <!-- Heading stays outside role="button" so screen readers list h2; sibling handle takes drags. -->
      <div class="relative flex min-h-8 min-w-0 flex-1 items-center gap-2 self-stretch pl-2">
        <div
          bind:this={heading}
          data-drag-handle
          data-drag-scope="column"
          data-drag-carried={lifted ? columnIdOf(option.id) : undefined}
          data-column-heading={option.id}
          role="button"
          tabindex="0"
          aria-label={name}
          aria-describedby={columnHelpId}
          class="absolute inset-0 cursor-grab rounded-md outline-none select-none [-webkit-touch-callout:none] focus-visible:ring-2 focus-visible:ring-ring"
        ></div>
        <div class="pointer-events-none relative flex min-w-0 items-center gap-2 select-none">
          {@render label()}
        </div>
      </div>
    {:else}
      <div
        data-column-heading={option.id}
        class="flex min-h-8 min-w-0 flex-1 items-center gap-2 self-stretch pl-2"
      >
        {@render label()}
      </div>
    {/if}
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
      scrollTop = el.scrollTop;
      scrolled = scrollTop;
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
          count={group.cards.length}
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
