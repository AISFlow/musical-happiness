<!--
  The heading of a day of the schedule: which day it is, how many lectures it has
  and how long they take, and its exams. The week over the schedule goes to it, so
  it takes the focus and keeps clear of the bar of the tabs. Never mounted on public
  share links.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    dDayLabel,
    type ExamDay,
    type LecturePace,
    type StudyLoad,
  } from '$lib/logic/lecture-pacing.ts';

  import { dayWithWeekday, runtimeText } from './course-schedule-labels.ts';

  interface Props {
    id: string;
    /** Null for the lectures that have no day. */
    date: string | null;
    isToday: boolean;
    load: StudyLoad;
    pace: LecturePace;
    exams: readonly ExamDay[];
    locale: string;
  }

  let { id, date, isToday, load, pace, exams, locale }: Props = $props();
</script>

<div class="flex flex-wrap items-center gap-2">
  <h3
    {id}
    tabindex="-1"
    class={['day-heading text-sm font-semibold tabular-nums', isToday && 'text-primary']}
  >
    {date === null ? m.course_plan_filter_unscheduled() : dayWithWeekday(date, locale)}
  </h3>
  {#if load.lectures > 0}
    <span class="text-xs text-muted-foreground tabular-nums" data-testid="plan-day-load">
      {m.course_plan_day_load({ count: load.lectures })}
      <!-- The time of some of them is told as theirs, not as the day's. -->
      {#if load.timed === load.lectures}
        · {runtimeText(load, pace)}
      {:else if load.timed > 0}
        · {m.course_plan_day_timed({ count: load.timed, time: runtimeText(load, pace) })}
      {/if}
    </span>
  {/if}
  {#each exams as exam (exam.id)}
    <span
      class="max-w-full rounded-md border border-primary/30 bg-primary/10 px-1.5 py-0.5 text-xs font-medium text-primary"
      data-testid="plan-day-exam"
    >
      {dDayLabel(exam.days)}
      {exam.title}
    </span>
  {/each}
</div>

<style>
  /* Gone to from the week above: under the bar of the tabs, which stays at the top. */
  .day-heading {
    scroll-margin-top: calc(var(--spacing-touch) + 1.25rem);
  }

  /* It may have been on the screen already: the day gone to is told apart all the same. */
  .day-heading:focus {
    outline: none;
    text-decoration: underline;
    text-underline-offset: 0.3em;
  }
</style>
