<!--
  The cards the hub of today names, by board: each opened by its title, and
  made done at a press where its board says what done is. A board that does
  not say offers the choices of its properties in its heading, to whoever may
  choose. The overdue ones can be chosen, and moved to another day together
  (`OverdueBar`).
-->
<script lang="ts">
  import CalendarArrowDownIcon from '@lucide/svelte/icons/calendar-arrow-down';
  import CheckIcon from '@lucide/svelte/icons/check';
  import RepeatIcon from '@lucide/svelte/icons/repeat';

  import DeadlineBadge from '$lib/components/deadline/DeadlineBadge.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { recurrenceText } from '$lib/components/recurrence/recurrence-text.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { parseCalendarDate } from '$lib/logic/dates.ts';
  import { isFixedDeadline } from '$lib/logic/deadline.ts';
  import { doneChoices } from '$lib/logic/done-rule.ts';
  import type { TodayCardItem } from '$lib/state/backend.ts';
  import type { TodayHubStore } from '$lib/state/today-hub.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';

  import { OverdueBatch } from './overdue-batch.svelte.ts';
  import OverdueBar from './OverdueBar.svelte';

  interface Props {
    store: TodayHubStore;
    /** The space a card is in, as the hub names it. */
    spaceOf: (card: TodayCardItem) => string;
    onOpen: (card: TodayCardItem) => void;
  }

  let { store, spaceOf, onOpen }: Props = $props();

  const batch = $derived(new OverdueBatch(store));
  let choosing = $state(false);
  /** The bar stays once every overdue card was moved, to say that they were. */
  const showsBar = $derived(choosing && (batch.overdue.length > 0 || batch.run !== undefined));

  const groups = $derived.by(() => {
    const cards = store.data?.cards ?? [];
    return cards
      .filter((card, at) => cards.findIndex((one) => one.boardId === card.boardId) === at)
      .map((first) => ({
        first,
        cards: cards.filter((card) => card.boardId === first.boardId),
      }));
  });

  function dueOf(card: TodayCardItem): string {
    if (card.overdueDays > 0) return m.today_hub_card_late({ days: card.overdueDays });
    return card.dueDate === store.data?.today ? m.today_hub_card_due_today() : card.dueDate;
  }
</script>

{#if groups.length > 0 || showsBar}
  <section class="grid grid-cols-1 gap-3" data-testid="today-hub-cards">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h3 class="text-sm font-medium text-muted-foreground">{m.today_hub_cards()}</h3>
      {#if batch.overdue.length > 0 || showsBar}
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          aria-expanded={showsBar}
          disabled={batch.busy}
          data-print-hide
          data-testid="overdue-choose"
          onclick={() => {
            choosing = !showsBar;
            batch.clear();
          }}
        >
          <CalendarArrowDownIcon class="size-4" aria-hidden="true" />
          {showsBar ? m.today_move_close() : m.today_move_title()}
        </Button>
      {/if}
    </div>
    {#if showsBar}
      <OverdueBar {batch} locale={store.workspace.locale} today={store.data?.today ?? ''} />
    {/if}
    {#each groups as group (group.first.boardId)}
      {@const read = store.board(group.first.boardId)}
      {@const choices =
        read && !read.board.doneWhen && read.canChooseDone
          ? doneChoices(read.board.cardProperties)
          : []}
      <div class="grid grid-cols-1 gap-1.5" data-testid="today-hub-board">
        <div class="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span class="text-sm font-medium">
            {group.first.boardTitle || m['Sidebar.untitled-board']()}
          </span>
          <span class="text-xs text-muted-foreground">{spaceOf(group.first)}</span>
          {#if choices.length > 0}
            <span class="flex flex-wrap items-center gap-1.5" data-testid="today-hub-done-pick">
              <span class="text-xs text-muted-foreground">{m.today_hub_done_pick()}</span>
              {#each choices as choice (choice.value)}
                <Button
                  variant="outline"
                  size="xs"
                  class="roomy:min-h-touch"
                  title={choice.label}
                  onclick={() => void store.chooseDone(group.first.boardId, choice.rule)}
                >
                  {choice.short}
                </Button>
              {/each}
            </span>
          {/if}
        </div>
        <ul class="grid grid-cols-1 gap-1.5">
          {#each group.cards as card (card.cardId)}
            {@const title = card.title || m['KanbanCard.untitled']()}
            <li class="flex items-center gap-1 rounded-md border pr-1">
              {#if showsBar && card.overdueDays > 0}
                <Checkbox
                  class="ml-3"
                  checked={batch.isChosen(card)}
                  disabled={batch.busy || !batch.canMove(card)}
                  aria-label={batch.canMove(card)
                    ? m.today_move_choose({ title })
                    : m.today_move_refused({ title })}
                  data-testid="overdue-check"
                  onCheckedChange={(chosen: boolean) => {
                    batch.choose(card, chosen);
                  }}
                />
              {/if}
              <button
                type="button"
                class="flex min-w-0 flex-1 items-center justify-between gap-3 rounded-md px-3 py-2 text-left hover:bg-accent/50 roomy:min-h-touch"
                onclick={() => {
                  onOpen(card);
                }}
              >
                <span class="min-w-0 flex-1 truncate font-medium">
                  {card.icon ? `${card.icon} ` : ''}{title}
                </span>
                {#if card.recurrence}
                  {@const repeatSummary = recurrenceText(
                    card.recurrence,
                    parseCalendarDate(card.dueDate),
                  )}
                  <span
                    class="inline-flex max-w-[11rem] min-w-0 shrink items-center gap-1 rounded bg-muted px-1.5 py-0.5 text-xs text-muted-foreground"
                    title={m.card_repeats({ how: repeatSummary })}
                    data-slot="today-card-repeats"
                  >
                    <RepeatIcon class="size-3 shrink-0" aria-hidden="true" />
                    <span class="truncate">{repeatSummary}</span>
                  </span>
                {/if}
                {#if isFixedDeadline(card.deadlineTzMode) && typeof card.dueAtMillis === 'number'}
                  <DeadlineBadge
                    mode={card.deadlineTzMode}
                    end={card.dueAtMillis}
                    locale={store.workspace.locale}
                    timeZone={store.workspace.regional.timeZone}
                    hourCycle={store.workspace.regional.hourCycle}
                  />
                {/if}
                <span
                  class={[
                    'shrink-0 text-xs',
                    card.overdueDays > 0 ? 'text-destructive' : 'text-muted-foreground',
                  ]}
                >
                  {dueOf(card)}
                </span>
              </button>
              {#if store.canMarkDone(card.boardId)}
                <IconButton
                  label={m.today_hub_card_done({ title })}
                  data-testid="today-hub-card-done"
                  onclick={() => void store.markDone(card)}
                >
                  <CheckIcon />
                </IconButton>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/each}
  </section>
{/if}
