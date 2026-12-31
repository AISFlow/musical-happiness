<!--
  Schedule tab of a course: how far the learner is and what is left at their
  playback speed, the exams ahead, the week from today at a glance, and every
  lecture under its day, the ones without a day last. Lectures are ticked off
  and moved to another day of the learner's own in place, today's go into the
  plan of the day, and the schedule is taken along as a calendar file or as
  Markdown. Never mounted on public share links (`/shared/...`).
-->
<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import { prefersReducedMotion } from 'svelte/motion';

  import CalendarClockIcon from '@lucide/svelte/icons/calendar-clock';
  import CalendarPlusIcon from '@lucide/svelte/icons/calendar-plus';
  import DownloadIcon from '@lucide/svelte/icons/download';
  import ListPlusIcon from '@lucide/svelte/icons/list-plus';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { parseCalendarDate } from '$lib/logic/dates.ts';
  import {
    dDayLabel,
    examDays,
    ROADMAP_FILTERS,
    roadmapDays,
    studyLoad,
    type LecturePace,
    type RoadmapFilter,
  } from '$lib/logic/lecture-pacing.ts';
  import { studyWeek } from '$lib/logic/study-week.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { ScheduledUnit } from '$lib/state/course-types.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';

  import { courseScheduleDialogChunk } from './course-chunks.ts';
  import {
    hasPlannerCalendar,
    plannerCalendar,
    plannerMarkdown,
    plannerTitle,
    type Planner,
  } from './course-schedule-export.ts';
  import { dayWithWeekday, runtimeText } from './course-schedule-labels.ts';
  import type { LecturePlanner } from './lecture-plan.ts';
  import LecturePaceControls from './LecturePaceControls.svelte';
  import PlanLecturesButton from './PlanLecturesButton.svelte';
  import ScheduleLectureRow from './ScheduleLectureRow.svelte';
  import ScheduleWeekStrip from './ScheduleWeekStrip.svelte';

  interface Props {
    course: CourseStore;
    unitHref: (unitId: string) => string;
    onOpenUnit: (unitId: string) => void;
    /** Opens the dialog that adds many lectures at once: for editors. */
    onBulkAdd: () => void;
    /** Starts and stops the time spent on a lecture, where time is kept. */
    timer?: Snippet<[string]> | undefined;
    /** The reader's plan of the day, for a learner's lectures of today. */
    planner?: LecturePlanner | undefined;
  }

  let { course, unitHref, onOpenUnit, onBulkAdd, timer, planner: dayPlan }: Props = $props();

  /** An exam is told of for as many days after it. */
  const EXAM_KEPT_DAYS = 7;
  /** How many lectures are drawn at first, and with each press for more; an exam alone on its day is as one. */
  const PAGE = 100;
  const FILTER_NAMES: Readonly<Record<RoadmapFilter, () => string>> = {
    all: m.course_plan_filter_all,
    overdue: m.course_plan_filter_overdue,
    today: m.course_plan_filter_today,
    upcoming: m.course_plan_filter_upcoming,
    unscheduled: m.course_plan_filter_unscheduled,
  };

  const uid = $props.id();
  const locale = $derived(course.workspace.locale);
  const today = $derived(course.schedule.today);
  const pace = $derived(course.lecturePace);
  const units = $derived(course.schedule.view?.units ?? []);
  const left = $derived(units.filter((unit) => !unit.completed));
  const load = $derived(studyLoad(left, pace));
  const exams = $derived.by(() => {
    const day = parseCalendarDate(today);
    const dated = day ? examDays(course.events.exams, day) : [];
    return dated.filter((exam) => exam.days >= -EXAM_KEPT_DAYS);
  });
  const week = $derived.by(() => {
    const day = parseCalendarDate(today);
    if (!day || course.schedule.scheduledUnitCount === 0) return [];
    const studyDays = course.schedule.schedule?.studyDays;
    return studyWeek(units, exams, { today: day, pace, studyDays });
  });
  const leftToday = $derived(left.filter((unit) => unit.effectiveDate === today));

  let filter = $state<RoadmapFilter>('all');
  let completed = $state(true);
  let limit = $state(PAGE);
  const days = $derived(roadmapDays(units, exams, { filter, completed, today }));
  const roomOf = (shown: typeof days): number =>
    shown.reduce((sum, day) => sum + Math.max(1, day.units.length), 0);
  const matching = $derived(roomOf(days));
  /** The days drawn, each with as many of its lectures as there is room for. */
  const drawn = $derived.by(() => {
    let room = limit;
    return days.flatMap((day) => {
      if (room <= 0) return [];
      const rows = day.units.slice(0, room);
      room -= Math.max(1, rows.length);
      return [{ ...day, rows, load: studyLoad(day.units, pace) }];
    });
  });

  let dialogOpen = $state(false);
  let incompleteOnly = $state(false);
  let told = $state('');
  let failed = $state('');
  let root = $state<HTMLElement>();

  const chapterOf = (unit: ScheduledUnit): string =>
    unit.parentId ? (course.unit(unit.parentId)?.title ?? '') : '';
  const planner = $derived<Planner>({
    title: course.course?.title ?? '',
    locale,
    today,
    pace,
    units: incompleteOnly ? left : units,
    exams,
    chapterOf,
  });
  const hasCalendar = $derived(hasPlannerCalendar(planner));

  /** A press redraws the lecture under another day, or takes it off the view: the focus follows. */
  async function follow(unitId: string, words: string): Promise<void> {
    told = words;
    await tick();
    if (document.activeElement !== document.body) return;
    const row = root?.querySelector<HTMLElement>(`[data-unit="${CSS.escape(unitId)}"] a`);
    (row ?? root)?.focus();
  }

  /** Goes to a day of the week: one the filter leaves out, or not drawn yet, is shown first. */
  async function goToDay(date: string): Promise<void> {
    if (!days.some((day) => day.date === date)) [filter, completed] = ['all', true];
    limit = Math.max(limit, roomOf(days.slice(0, days.findIndex((day) => day.date === date) + 1)));
    await tick();
    const heading = document.getElementById(`${uid}-${date}`);
    heading?.focus({ preventScroll: true });
    heading?.scrollIntoView({
      block: 'start',
      behavior: prefersReducedMotion.current ? 'auto' : 'smooth',
    });
  }

  function save(text: string, type: string, extension: string): void {
    saveBlob(new Blob([text], { type }), fileName(plannerTitle(planner), extension, 'FVOCI'));
  }

  function saveCalendar(): void {
    const hrefOf = (unitId: string): string => new URL(unitHref(unitId), location.href).href;
    save(plannerCalendar(planner, hrefOf, Date.now()), 'text/calendar;charset=utf-8', '.ics');
  }

  function saveMarkdown(): void {
    save(plannerMarkdown(planner), 'text/markdown;charset=utf-8', '.md');
  }
</script>

{#snippet summary()}
  <header class="flex flex-wrap items-start justify-between gap-3 border-b pb-3">
    <div class="min-w-48 flex-1">
      <h2 class="text-xl font-semibold">{m.course_tab_schedule()}</h2>
      {#if course.canTrackProgress}
        <p class="mt-0.5 text-sm text-muted-foreground tabular-nums" data-testid="plan-progress">
          {m.course_progress_rate({
            percent: course.progress.percent,
            completed: course.progress.completedUnits,
            total: course.progress.totalUnits,
          })}
        </p>
      {/if}
      <p class="mt-0.5 text-sm text-muted-foreground tabular-nums" data-testid="plan-runtime">
        {m.course_pace_runtime()}: {runtimeText(load, pace)}
      </p>
    </div>
    <div class="flex flex-wrap items-center gap-2" data-print-hide>
      {#if course.canEdit || course.canTrackProgress}
        <Button
          variant="outline"
          size="sm"
          class="gap-1.5 roomy:min-h-touch"
          aria-haspopup="dialog"
          data-testid="plan-setup"
          onclick={() => {
            dialogOpen = true;
          }}
        >
          <CalendarClockIcon class="size-3.5" aria-hidden="true" />
          {m.course_plan_setup()}
        </Button>
      {/if}
      {#if course.canEdit}
        <Button
          variant="outline"
          size="sm"
          class="gap-1.5 roomy:min-h-touch"
          aria-haspopup="dialog"
          data-testid="plan-bulk-add"
          onclick={onBulkAdd}
        >
          <ListPlusIcon class="size-3.5" aria-hidden="true" />
          {m.course_bulk_open()}
        </Button>
      {/if}
    </div>
  </header>
  <div class="flex flex-wrap items-center gap-2">
    <LecturePaceControls
      {pace}
      buffered
      onChange={(next: LecturePace) => {
        course.setLecturePace(next);
      }}
    />
  </div>
  {#if exams.length > 0}
    <ul class="flex flex-wrap items-center gap-1.5 text-xs" aria-label={m.course_exams_title()}>
      {#each exams as exam (exam.id)}
        <li
          class={[
            'max-w-full rounded-md border px-1.5 py-0.5 font-medium tabular-nums',
            exam.days < 0
              ? 'border-border bg-muted/60 text-muted-foreground'
              : 'border-primary/30 bg-primary/10 text-primary',
          ]}
          title={dayWithWeekday(exam.date, locale)}
          data-testid="plan-exam"
        >
          {dDayLabel(exam.days)}
          {exam.title}
        </li>
      {/each}
    </ul>
  {/if}
{/snippet}

{#snippet tools()}
  <div class="flex flex-wrap items-center gap-1.5" data-print-hide>
    <div
      class="flex min-w-0 flex-wrap items-center gap-1.5"
      role="group"
      aria-label={m.course_plan_filter()}
    >
      {#each ROADMAP_FILTERS as one (one)}
        <button
          type="button"
          aria-pressed={filter === one}
          data-testid="plan-filter-{one}"
          class={[
            'min-h-8 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
            filter === one
              ? 'border-foreground bg-foreground text-background'
              : 'border-border bg-background text-muted-foreground hover:bg-muted',
          ]}
          onclick={() => {
            [filter, limit] = [one, PAGE];
          }}
        >
          {FILTER_NAMES[one]()}
        </button>
      {/each}
    </div>
    <label class="flex cursor-pointer items-center gap-2 text-sm roomy:min-h-touch">
      <Checkbox bind:checked={completed} data-testid="plan-show-completed" />
      <span>{m.course_plan_show_completed()}</span>
    </label>
  </div>
  <div
    class="flex flex-wrap items-center gap-2"
    role="group"
    aria-label={m.course_plan_export()}
    data-print-hide
  >
    <Button
      type="button"
      variant="outline"
      size="sm"
      class="gap-1.5 roomy:min-h-touch"
      disabled={!hasCalendar}
      title={hasCalendar ? undefined : m.course_plan_export_ics_none()}
      aria-describedby={hasCalendar ? undefined : `${uid}-no-calendar`}
      data-testid="plan-export-ics"
      onclick={saveCalendar}
    >
      <CalendarPlusIcon class="size-3.5" aria-hidden="true" />
      {m.course_plan_export_ics()}
    </Button>
    <CopyButton
      text={plannerMarkdown(planner)}
      label={m.markdown_copy()}
      size="sm"
      class="gap-1.5"
      testId="plan-copy-markdown"
      onCopied={() => {
        failed = '';
      }}
      onFailed={() => {
        failed = m.course_plan_export_copy_failed();
      }}
    />
    <Button
      type="button"
      variant="outline"
      size="sm"
      class="gap-1.5 roomy:min-h-touch"
      data-testid="plan-download-markdown"
      onclick={saveMarkdown}
    >
      <DownloadIcon class="size-3.5" aria-hidden="true" />
      {m.course_plan_export_download()}
    </Button>
    <label class="flex cursor-pointer items-center gap-2 text-sm roomy:min-h-touch">
      <Checkbox bind:checked={incompleteOnly} data-testid="plan-export-incomplete" />
      <span>{m.course_plan_export_incomplete()}</span>
    </label>
    {#if !hasCalendar}
      <p
        id="{uid}-no-calendar"
        class="text-xs text-muted-foreground"
        data-testid="plan-export-ics-none"
      >
        {m.course_plan_export_ics_none()}
      </p>
    {/if}
  </div>
{/snippet}

<div
  bind:this={root}
  tabindex="-1"
  class="mx-auto flex w-full max-w-3xl flex-col gap-4 px-4 py-6 outline-none sm:px-6"
  data-testid="course-schedule-tab"
>
  <p class="sr-only" role="status" data-testid="plan-told">{told}</p>
  {@render summary()}
  {#if units.length === 0}
    <p class="py-10 text-center text-sm text-muted-foreground" data-testid="plan-no-units">
      {course.schedule.view ? m.course_no_units() : m.app_loading()}
    </p>
  {:else}
    {#if week.length > 0}
      <ScheduleWeekStrip days={week} {locale} onPick={(date: string) => void goToDay(date)} />
    {/if}
    {#if dayPlan?.date === today && leftToday.length > 0}
      <PlanLecturesButton lectures={leftToday} {pace} planner={dayPlan} />
    {/if}
    {@render tools()}
    {#if failed !== ''}<p class="text-xs text-destructive" role="alert">{failed}</p>{/if}
    {#each drawn as day (day.date ?? '')}
      <section
        class="flex flex-col gap-2.5"
        aria-labelledby="{uid}-{day.date ?? 'none'}"
        data-testid="plan-day"
        data-date={day.date ?? ''}
      >
        <div class="flex flex-wrap items-center gap-2">
          <h3
            id="{uid}-{day.date ?? 'none'}"
            tabindex="-1"
            class={[
              'day-heading text-sm font-semibold tabular-nums',
              day.date === today && 'text-primary',
            ]}
          >
            {day.date === null
              ? m.course_plan_filter_unscheduled()
              : dayWithWeekday(day.date, locale)}
          </h3>
          {#if day.units.length > 0}
            <span class="text-xs text-muted-foreground tabular-nums" data-testid="plan-day-load">
              {m.course_plan_day_load({ count: day.units.length })}
              {#if day.load.rawMinutes > 0}· {runtimeText(day.load, pace)}{/if}
            </span>
          {/if}
          {#each day.exams as exam (exam.id)}
            <span
              class="max-w-full rounded-md border border-primary/30 bg-primary/10 px-1.5 py-0.5 text-xs font-medium text-primary"
              data-testid="plan-day-exam"
            >
              {dDayLabel(exam.days)}
              {exam.title}
            </span>
          {/each}
        </div>
        {#if day.rows.length > 0}
          <ul class="flex flex-col gap-2">
            {#each day.rows as unit (unit.unitId)}
              <ScheduleLectureRow
                {course}
                {unit}
                chapter={chapterOf(unit)}
                href={unitHref(unit.unitId)}
                onOpen={onOpenUnit}
                onMoved={(unitId: string, words: string) => void follow(unitId, words)}
                {timer}
              />
            {/each}
          </ul>
        {/if}
      </section>
    {:else}
      <p class="py-10 text-center text-sm text-muted-foreground" data-testid="plan-empty">
        {m.course_plan_empty()}
      </p>
    {/each}
    {#if matching > limit}
      <Button
        variant="outline"
        size="sm"
        class="self-center roomy:min-h-touch"
        data-testid="plan-more"
        onclick={() => {
          limit += PAGE;
        }}
      >
        {m.course_plan_more({ count: Math.min(PAGE, matching - limit) })}
      </Button>
    {/if}
  {/if}
</div>

{#if course.canEdit || course.canTrackProgress}
  <LazyDialog chunk={courseScheduleDialogChunk} bind:open={dialogOpen}>
    {#snippet children(CourseScheduleDialog)}
      <CourseScheduleDialog bind:open={dialogOpen} {course} />
    {/snippet}
  </LazyDialog>
{/if}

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
