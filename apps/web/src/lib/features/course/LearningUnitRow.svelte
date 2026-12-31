<!--
  One unit of today's learning: done at one press, its course and title, which
  lead to it, how much of it there is and where the reader stopped, and another
  day for it at one press.
-->
<script lang="ts">
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import BookmarkIcon from '@lucide/svelte/icons/bookmark';
  import CircleIcon from '@lucide/svelte/icons/circle';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LearningTodayItem } from '$lib/state/course-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { formatAmount } from './course-schedule-labels.ts';
  import { openLink } from './open-link.ts';

  interface Props {
    item: LearningTodayItem;
    kind: 'overdue' | 'today';
    /** It is being completed, or given another day. */
    busy: boolean;
    href: string;
    onOpen: () => void;
    onComplete: () => void;
    onMove: (daysFromToday: number) => void;
  }

  let { item, kind, busy, href, onOpen, onComplete, onMove }: Props = $props();

  const LATER_DAYS = [1, 3, 7];

  const amountText = $derived(formatAmount(item.amount, item.amountUnit));
  const unitTitle = $derived(item.title || m.course_unit_untitled());
</script>

<li
  data-testid="learning-{kind}-item"
  data-unit={item.unitId}
  class="flex items-start gap-3 rounded-lg border bg-card px-3 py-2.5 transition-colors hover:bg-muted/40"
>
  <button
    type="button"
    disabled={busy}
    aria-label={m.learning_today_complete({ title: unitTitle })}
    data-testid="learning-item-complete"
    class="mt-0.5 grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-muted hover:text-primary disabled:opacity-50 roomy:size-touch"
    onclick={onComplete}
  >
    <CircleIcon class="size-4.5" aria-hidden="true" />
  </button>

  <div class="flex min-w-0 flex-1 flex-col gap-1">
    <a
      {href}
      class="flex min-w-0 flex-1 flex-col gap-1 outline-none focus-visible:ring-2 focus-visible:ring-ring"
      onclick={(event) => {
        openLink(event, onOpen);
      }}
    >
      <div class="flex flex-wrap items-center gap-1.5">
        <span
          class="inline-flex max-w-full items-center gap-1 rounded bg-muted px-1.5 py-0.5 text-xs font-medium text-muted-foreground"
        >
          <BookOpenIcon class="size-3 shrink-0" aria-hidden="true" />
          <span class="truncate">{item.courseTitle || m.course_untitled()}</span>
        </span>
        {#if item.myPlannedDate !== null}
          <span
            class="rounded border border-border bg-background px-1.5 py-0.5 text-[0.6875rem] text-muted-foreground"
            data-testid="learning-item-personal"
          >
            {m.course_unit_my_date_personal()}
          </span>
        {/if}
      </div>

      <span class="truncate text-sm font-medium text-foreground" data-testid="learning-item-title">
        {unitTitle}
      </span>

      <div class="flex flex-wrap items-center gap-2 text-xs tabular-nums">
        <span
          class={['font-medium', kind === 'overdue' ? 'text-destructive' : 'text-primary']}
          data-testid="learning-item-date"
        >
          {item.effectiveDate}
        </span>
        {#if amountText !== ''}
          <span
            class="rounded bg-muted px-1.5 py-0.5 text-muted-foreground"
            data-testid="learning-item-amount"
          >
            {amountText}
          </span>
        {/if}
        {#if item.lastPosition}
          <span
            class="flex min-w-0 items-center gap-1 rounded bg-muted px-1.5 py-0.5 text-muted-foreground"
            data-testid="learning-item-position"
          >
            <BookmarkIcon class="size-3.5 shrink-0" aria-hidden="true" />
            <span class="sr-only">{m.course_last_position_label()}</span>
            <span class="truncate">{item.lastPosition}</span>
          </span>
        {/if}
      </div>
    </a>
    <div
      class="flex flex-wrap items-center gap-1.5"
      role="group"
      aria-label={m.learning_today_move({ title: unitTitle })}
    >
      {#each kind === 'overdue' ? [0, ...LATER_DAYS] : LATER_DAYS as days (days)}
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="h-7 px-2 text-xs tabular-nums roomy:min-h-touch roomy:min-w-touch"
          aria-label={days === 0
            ? m.course_plan_to_today_label({ title: unitTitle })
            : m.learning_today_postpone({ title: unitTitle, days })}
          disabled={busy}
          data-testid="learning-item-move-{days}"
          onclick={() => {
            onMove(days);
          }}
        >
          {days === 0 ? m.course_plan_to_today() : `+${days}`}
        </Button>
      {/each}
    </div>
  </div>
</li>
