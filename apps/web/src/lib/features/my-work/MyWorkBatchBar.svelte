<!--
  What is done to the cards chosen in the list together: due on another day or on none, done, the
  reader's or not. The board of each says whether it can be; how it went is said over the bar
  (MyWorkScreen.svelte). A day picked waits for its button, as a date typed is a date with each
  digit of its year.
-->
<script lang="ts">
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
  import { displayDay } from '$lib/logic/format.ts';
  import { BATCH_DAYS, type BatchAction } from '$lib/logic/my-work-batch.ts';
  import { rescheduleDay } from '$lib/logic/today-reschedule.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { WorkTriage } from './my-work-triage.svelte.ts';

  interface Props {
    triage: WorkTriage;
    today: CalendarDate;
    locale: string;
    onApply: (action: BatchAction) => void;
    onClear: () => void;
  }

  let { triage, today, locale, onApply, onClear }: Props = $props();

  const DAY_NAMES = {
    today: m.today_move_today,
    tomorrow: m.today_move_tomorrow,
    nextMonday: m.today_move_monday,
  };

  let picked = $state('');
  const day = $derived(parseCalendarDate(picked));
  // Unavailable rather than disabled while it works, for the focus to stay on what was pressed.
  const busy = $derived(triage.run !== undefined);
</script>

{#snippet press(id: string, label: string, action: BatchAction, hint = '')}
  <Button
    variant="outline"
    size="sm"
    class="aria-disabled:opacity-50 roomy:min-h-touch"
    aria-disabled={busy ? 'true' : undefined}
    data-testid="my-work-batch-{id}"
    onclick={() => {
      onApply(action);
    }}
  >
    {label}
    {#if hint}<span class="font-normal text-muted-foreground">{hint}</span>{/if}
  </Button>
{/snippet}

<div
  class="bar"
  role="region"
  aria-label={m.bulk_actions()}
  aria-busy={busy}
  data-testid="my-work-batch"
>
  <p class="count" data-testid="my-work-batch-count">
    {#if triage.run}
      {m.my_work_batch_progress({ done: triage.run.answered, total: triage.run.total })}
    {:else}
      {m.bulk_selected_count({ count: triage.count })}
    {/if}
  </p>
  <div class="actions">
    <div class="set" role="group" aria-label={m.my_work_by_due()}>
      {#each BATCH_DAYS as preset (preset)}
        {@const on = rescheduleDay(preset, today)}
        {@render press(
          preset,
          DAY_NAMES[preset](),
          { kind: 'due', day: on },
          displayDay(on, locale),
        )}
      {/each}
      <input
        type="date"
        class="h-7 rounded-md border border-input-border bg-background px-2 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 fine:md:text-sm roomy:min-h-touch"
        aria-label={m.my_work_batch_date()}
        data-testid="my-work-batch-date"
        bind:value={picked}
      />
      {#if day}
        {@render press('set', m.my_work_batch_set(), { kind: 'due', day })}
      {/if}
      {@render press('undated', m.my_work_due_clear(), { kind: 'due', day: undefined })}
    </div>
    <div class="set">
      {@render press('done', m.my_work_batch_done(), { kind: 'done' })}
      {@render press('claim', m.my_work_batch_claim(), { kind: 'claim' })}
      {@render press('unassign', m.my_work_batch_unassign(), { kind: 'unassign' })}
    </div>
  </div>
  <div class="clear">
    <IconButton
      variant="quiet"
      label={m.bulk_clear()}
      tooltipSide="top"
      aria-disabled={busy ? 'true' : undefined}
      class="aria-disabled:opacity-50"
      data-testid="my-work-batch-clear"
      onclick={onClear}
    >
      <XIcon aria-hidden="true" />
    </IconButton>
  </div>
</div>

<style>
  .bar {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-areas: 'count clear' 'actions actions';
    align-items: center;
    gap: 0.25rem 0.75rem;
    padding: 0.375rem 0.5rem 0.375rem 0.75rem;
    border: 1px solid var(--border);
    border-radius: 0.75rem;
    background: var(--popover);
    color: var(--popover-foreground);
    box-shadow: 0 4px 16px color-mix(in oklab, var(--foreground) 16%, transparent);
  }

  .count {
    grid-area: count;
    font-size: 0.875rem;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }

  .clear {
    grid-area: clear;
  }

  /* One line that scrolls where there is no room for all, so that the list stays in sight. */
  .actions {
    display: flex;
    grid-area: actions;
    gap: 0.25rem 1rem;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    padding: 3px;
    margin: -3px;
  }

  .set {
    display: flex;
    flex: none;
    gap: 0.25rem;
  }

  @container my-work (min-width: 48rem) {
    .bar {
      grid-template-columns: auto minmax(0, 1fr) auto;
      grid-template-areas: 'count actions clear';
    }

    .actions {
      flex-wrap: wrap;
    }

    .set {
      flex: 0 1 auto;
      flex-wrap: wrap;
    }
  }
</style>
