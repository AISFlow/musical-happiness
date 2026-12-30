<!--
  What the schedule being set asks of a learner: the lectures left and how long
  they take at the learner's speed, what each study day has to hold until the
  target date, and how that date lies to the exams. The other way round, it works
  out the target date from what the learner means to do a day, and puts it in the
  form on request. It writes no date anywhere itself.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { studyDatesInRange } from '$lib/logic/course-schedule.ts';
  import { parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
  import {
    dailyNeed,
    examDays,
    GOAL_BOUNDS,
    studyLoad,
    targetOfGoal,
    type DailyGoal,
    type ExamDay,
    type LecturePace,
  } from '$lib/logic/lecture-pacing.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { dayWithWeekday, minutesText, runtimeText } from './course-schedule-labels.ts';
  import LecturePaceControls from './LecturePaceControls.svelte';

  interface Props {
    course: CourseStore;
    /** The day a redistribution deals from, which is counted from here as well, and the target. */
    from: string;
    target: string;
    studyDays: number;
    disabled: boolean;
    onTarget: (date: CalendarDate) => void;
  }

  let { course, from, target, studyDays, disabled, onTarget }: Props = $props();

  /** The exams told of: the next ones, which a target date is set for. */
  const EXAMS_SHOWN = 4;

  const uid = $props.id();
  const pace = $derived(course.lecturePace);
  const units = $derived(course.schedule.view?.units ?? []);
  const remaining = $derived(units.filter((unit) => !unit.completed));
  const load = $derived(studyLoad(remaining, pace));
  const start = $derived(parseCalendarDate(from));
  const end = $derived(parseCalendarDate(target));
  const days = $derived(start && end ? studyDatesInRange(start, end, studyDays).length : 0);
  const need = $derived(dailyNeed(load, days));

  let kind = $state<DailyGoal['kind']>('lectures');
  let perDay = $state<Record<DailyGoal['kind'], number | null>>({ lectures: 2, minutes: 90 });
  const bounds = $derived(GOAL_BOUNDS[kind]);
  const goalFits = $derived.by(() => {
    const value = perDay[kind];
    return Number.isInteger(value) && (value ?? 0) >= bounds.min && (value ?? 0) <= bounds.max;
  });
  const goal = $derived(
    start && goalFits
      ? targetOfGoal(remaining, pace, { kind, perDay: perDay[kind] ?? 0 }, start, studyDays)
      : undefined,
  );

  const exams = $derived(
    end
      ? examDays(course.events.exams, end)
          .filter((exam) => exam.date >= course.schedule.today)
          .slice(0, EXAMS_SHOWN)
      : [],
  );

  /** What the fullest day holds past the goal: its lectures, and the time where that is known. */
  function peakText(minutes: number, lectures: number | undefined): string {
    const time = minutesText(minutes);
    if (lectures === undefined) return m.course_pace_goal_peak({ time });
    const over = { lectures, goal: perDay.lectures ?? 0 };
    return minutes > 0
      ? m.course_pace_goal_over_timed({ ...over, time })
      : m.course_pace_goal_over(over);
  }

  function examText({ title, days: before }: ExamDay): string {
    if (before === 0) return m.course_pace_exam_same({ title });
    return before > 0
      ? m.course_pace_exam_before({ title, days: before })
      : m.course_pace_exam_late({ title, days: -before });
  }
</script>

{#snippet fact(label: string, value: string, testId: string)}
  <div class="flex flex-wrap items-center justify-between gap-2">
    <dt class="text-muted-foreground">{label}</dt>
    <dd class="font-medium tabular-nums" data-testid={testId}>{value}</dd>
  </div>
{/snippet}

<section
  class="grid gap-3 border-t pt-4"
  aria-labelledby="{uid}-pace"
  data-testid="schedule-pacing-card"
>
  <h3 id="{uid}-pace" class="text-sm font-semibold">{m.course_pace_title()}</h3>
  <div class="flex flex-wrap items-center gap-2">
    <LecturePaceControls
      {pace}
      buffered
      onChange={(next: LecturePace) => {
        course.setLecturePace(next);
      }}
    />
  </div>

  {#if units.length > 0 && load.lectures === 0}
    <p class="text-xs text-muted-foreground">{m.course_pace_done()}</p>
  {:else}
    <dl class="grid gap-1.5 rounded-lg border bg-card p-3 text-xs">
      {@render fact(
        m.course_pace_left(),
        m.course_pace_left_value({ left: load.lectures, total: units.length }),
        'pace-left',
      )}
      {@render fact(m.course_pace_runtime(), runtimeText(load, pace), 'pace-runtime')}
      {#if start}
        {@render fact(
          m.course_pace_from(),
          dayWithWeekday(start, course.workspace.locale),
          'pace-from',
        )}
      {/if}
      {@render fact(m.course_pace_days(), m.course_pace_days_value({ count: days }), 'pace-days')}
      {#if need}
        {@render fact(
          m.course_pace_daily(),
          m.course_pace_daily_value({
            lectures: need.lectures,
            time: minutesText(need.minutes),
          }),
          'pace-daily',
        )}
      {/if}
    </dl>
    {#if load.timed < load.lectures}
      <p class="text-xs text-muted-foreground" data-testid="pace-untimed">
        {m.course_pace_untimed({ count: load.lectures - load.timed })}
      </p>
    {/if}

    <div class="grid gap-2 rounded-lg border bg-card p-3" role="group" aria-labelledby="{uid}-goal">
      <h4 id="{uid}-goal" class="text-xs font-medium">{m.course_pace_goal()}</h4>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div class="grid min-w-0 gap-1.5">
          <Label for="{uid}-kind">{m.course_pace_goal_kind()}</Label>
          <select
            id="{uid}-kind"
            class="h-8 w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm roomy:min-h-touch"
            data-testid="pace-goal-kind"
            bind:value={kind}
          >
            <option value="lectures">{m.course_pace_goal_lectures()}</option>
            <option value="minutes">{m.course_pace_goal_minutes()}</option>
          </select>
        </div>
        <div class="grid min-w-0 gap-1.5">
          <Label for="{uid}-per-day">
            {kind === 'lectures' ? m.course_pace_goal_lectures() : m.course_pace_goal_minutes()}
          </Label>
          <Input
            id="{uid}-per-day"
            type="number"
            inputmode="numeric"
            min={bounds.min}
            max={bounds.max}
            bind:value={perDay[kind]}
            aria-invalid={goalFits ? undefined : 'true'}
            aria-describedby="{uid}-goal-date"
            data-testid="pace-goal-per-day"
            class="tabular-nums roomy:min-h-touch"
          />
        </div>
      </div>
      <div class="flex flex-wrap items-center justify-between gap-2">
        <p
          id="{uid}-goal-date"
          class={['text-xs', goalFits ? 'text-muted-foreground' : 'text-destructive']}
          role="status"
          data-testid="pace-goal-date"
        >
          {#if !goalFits}
            {m.course_pace_goal_error(bounds)}
          {:else if goal}
            {m.course_pace_goal_result({
              date: dayWithWeekday(goal.date, course.workspace.locale),
            })}
            {#if goal.peakMinutes !== undefined}
              <span class="block" data-testid="pace-goal-peak">
                {peakText(goal.peakMinutes, goal.peakLectures)}
              </span>
            {/if}
          {:else}
            {m.course_pace_goal_none()}
          {/if}
        </p>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          class="roomy:min-h-touch"
          disabled={disabled || !goal}
          data-testid="pace-goal-apply"
          onclick={() => {
            if (goal) onTarget(goal.date);
          }}
        >
          {m.course_pace_goal_apply()}
        </Button>
      </div>
    </div>
  {/if}

  {#if exams.length > 0}
    <ul class="flex flex-wrap items-center gap-1.5 text-xs" aria-label={m.course_pace_exams()}>
      {#each exams as exam (exam.id)}
        <li
          class={[
            'max-w-full rounded-md border px-1.5 py-0.5 font-medium tabular-nums',
            exam.days < 0
              ? 'border-destructive/40 bg-destructive/10 text-destructive'
              : 'border-primary/30 bg-primary/10 text-primary',
          ]}
          data-testid="pace-exam"
          data-late={exam.days < 0 ? 'true' : 'false'}
        >
          {examText(exam)}
        </li>
      {/each}
    </ul>
  {/if}
</section>
