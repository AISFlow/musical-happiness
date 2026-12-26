<!--
  Moves the overdue cards chosen on today's list to another day together: today,
  tomorrow, the next Monday or a week from today, each to the day it shows, which
  is another once it is midnight for the reader. It counts them as they go, and
  leaves chosen the ones that could not be moved, to be tried again.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDay, displayWeekday } from '$lib/logic/format.ts';
  import {
    RESCHEDULE_PRESETS,
    rescheduleDay,
    type ReschedulePreset,
  } from '$lib/logic/today-reschedule.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { OverdueBatch } from './overdue-batch.svelte.ts';

  interface Props {
    batch: OverdueBatch;
    locale: string;
  }

  let { batch, locale }: Props = $props();

  const today = new DeviceToday(() => batch.timeZone);

  const count = $derived(batch.chosen.length);
  const all = $derived(count > 0 && count === batch.movable.length);
  const stuck = $derived(batch.overdue.length - batch.movable.length);
  const run = $derived(batch.run);

  function presetName(preset: ReschedulePreset): string {
    switch (preset) {
      case 'today':
        return m.today_move_today();
      case 'tomorrow':
        return m.today_move_tomorrow();
      case 'nextMonday':
        return m.today_move_monday();
      case 'inAWeek':
        return m.today_move_week();
    }
  }

  const presets = $derived(
    RESCHEDULE_PRESETS.map((preset) => {
      const day = rescheduleDay(preset, today.date);
      return {
        preset,
        day,
        name: presetName(preset),
        date: `${displayDay(day, locale)} (${displayWeekday(day, locale)})`,
      };
    }),
  );

  const outcome = $derived.by(() => {
    if (!run) return '';
    if (!run.over) return m.today_move_progress({ done: run.moved + run.failed, total: run.total });
    return run.failed > 0
      ? m.today_move_partly({ moved: run.moved, failed: run.failed })
      : m.today_move_done({ moved: run.moved, day: displayDay(run.day, locale) });
  });
</script>

<div class="overdue-bar" role="group" aria-label={m.today_move_title()} data-testid="overdue-bar">
  <div class="flex flex-wrap items-center gap-2">
    <span class="text-sm tabular-nums" data-testid="overdue-chosen">
      {m.today_move_chosen({ count, total: batch.movable.length })}
    </span>
    <Button
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      disabled={batch.busy || all || batch.movable.length === 0}
      data-testid="overdue-all"
      onclick={() => {
        batch.chooseAll();
      }}
    >
      {m.today_move_all()}
    </Button>
    <Button
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      disabled={batch.busy || count === 0}
      data-testid="overdue-clear"
      onclick={() => {
        batch.clear();
      }}
    >
      {m.today_move_clear()}
    </Button>
  </div>
  <div class="overdue-days">
    {#each presets as { preset, day, name, date } (preset)}
      <Button
        variant="outline"
        size="sm"
        class="h-auto min-w-0 flex-col gap-0 py-1 roomy:min-h-touch"
        disabled={batch.busy || count === 0}
        data-testid="overdue-to-{preset}"
        onclick={() => void batch.moveTo(day)}
      >
        <span>{name}</span>
        <span class="text-xs font-normal text-muted-foreground">{date}</span>
      </Button>
    {/each}
  </div>
  {#if stuck > 0}
    <p class="text-xs text-muted-foreground" data-testid="overdue-stuck">
      {m.today_move_stuck({ count: stuck })}
    </p>
  {/if}
  <p
    class={['text-sm', run?.over && run.failed > 0 && 'text-destructive']}
    role="status"
    data-testid="overdue-outcome"
  >
    {outcome}
  </p>
</div>
