<!--
  The seven days from today of a course's schedule at a glance, over its days one
  by one: how many lectures each has and how long they take at the learner's
  pace, the days that are none to study on, and the exams of the week. A day with
  something on it leads to it below. Never mounted on public share links.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import { displayDayNumber, displayWeekday } from '$lib/logic/format.ts';
  import { dDayLabel } from '$lib/logic/lecture-pacing.ts';
  import type { StudyDay } from '$lib/logic/study-week.ts';

  import { dayWithWeekday, minutesText } from './course-schedule-labels.ts';

  interface Props {
    /** Today first. */
    days: readonly StudyDay[];
    locale: string;
    onPick: (date: CalendarDate) => void;
  }

  let { days, locale, onPick }: Props = $props();

  const uid = $props.id();
</script>

{#snippet summary({ date, load, isRest, exams }: StudyDay, isToday: boolean)}
  <span class={['text-xs font-medium tabular-nums', isToday ? 'text-primary' : 'text-foreground']}>
    {isToday ? m.course_plan_filter_today() : displayWeekday(date, locale)}
    {displayDayNumber(date, locale)}
  </span>
  {#if isRest}
    <span class="text-xs text-muted-foreground" data-testid="plan-week-rest">
      {m.course_week_rest()}
    </span>
  {/if}
  {#if !isRest || load.lectures > 0}
    <span
      class={[
        'text-xs tabular-nums',
        load.lectures > 0 ? 'text-foreground' : 'text-muted-foreground',
      ]}
    >
      {m.course_plan_day_load({ count: load.lectures })}
    </span>
  {/if}
  <!-- No time where a lecture has no length: that of the others is not the day's. -->
  {#if load.timed > 0 && load.timed === load.lectures}
    <span class="text-xs text-muted-foreground tabular-nums">{minutesText(load.minutes)}</span>
  {/if}
  {#each exams as exam (exam.id)}
    <span class="exam text-xs font-medium text-primary" data-testid="plan-week-exam">
      {dDayLabel(exam.days)}
      {exam.title}
    </span>
  {/each}
  <span class="sr-only">{dayWithWeekday(date, locale)}</span>
{/snippet}

<div class="flex flex-col gap-1.5" data-testid="plan-week">
  <p id="{uid}-week" class="text-xs font-medium text-muted-foreground">{m.course_week_title()}</p>
  <ul class="week" aria-labelledby="{uid}-week">
    {#each days as day, at (day.date)}
      <li
        data-testid="plan-week-day"
        data-week-date={day.date}
        aria-current={at === 0 ? 'date' : undefined}
      >
        {#if day.load.lectures > 0 || day.exams.length > 0}
          <button
            type="button"
            class="day rounded-md border bg-card hover:bg-muted"
            onclick={() => {
              onPick(day.date);
            }}
          >
            {@render summary(day, at === 0)}
          </button>
        {:else}
          <div class="day rounded-md border border-dashed">{@render summary(day, at === 0)}</div>
        {/if}
      </li>
    {/each}
  </ul>
</div>

<style>
  /* Seven in a row where they fit; on a phone in two, none of them off the screen. */
  .week {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(5.25rem, 1fr));
    gap: 0.375rem;
  }

  .day {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.125rem;
    width: 100%;
    height: 100%;
    min-height: 2.75rem;
    padding: 0.375rem 0.5rem;
    text-align: start;
  }

  button.day {
    cursor: pointer;
  }

  .exam {
    max-width: 100%;
    overflow-wrap: anywhere;
  }
</style>
