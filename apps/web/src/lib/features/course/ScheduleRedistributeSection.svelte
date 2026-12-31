<!--
  Dealing the units out anew from a day on: the learner's own that are left, or
  the course's shared dates (editors, asked again first). Before either is pressed
  it says what would change, by the same arithmetic the server deals with. Overdue
  units stay where they are until one of them is.
-->
<script lang="ts">
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { validateScheduleWindow } from '$lib/logic/course-schedule.ts';
  import { parseCalendarDate } from '$lib/logic/dates.ts';
  import { previewRedistribution, type PlanSpan } from '$lib/logic/lecture-pacing.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { minutesText } from './course-schedule-labels.ts';

  interface Props {
    course: CourseStore;
    fromDate: string;
    /** The days to deal the units over, as the form has them. */
    from: string;
    target: string;
    studyDays: number;
    fromError: string | undefined;
    busy: boolean;
    onMine: () => void;
    onShared: () => void;
  }

  let {
    course,
    fromDate = $bindable(),
    from,
    target,
    studyDays,
    fromError,
    busy,
    onMine,
    onShared,
  }: Props = $props();

  const uid = $props.id();
  const units = $derived(course.schedule.view?.units ?? []);
  /** Undefined while the form says nothing to deal over: nothing is foretold then. */
  const window = $derived.by(() => {
    const [first, last] = [parseCalendarDate(from), parseCalendarDate(target)];
    const fits = validateScheduleWindow(from, target, studyDays, 'fromDate').length === 0;
    return first && last && fits ? { from: first, target: last, studyDays } : undefined;
  });
</script>

{#snippet span(label: string, dates: PlanSpan | undefined, testId: string)}
  <div class="grid gap-0.5" data-testid={testId}>
    <dt class="text-muted-foreground">{label}</dt>
    <dd class="tabular-nums">
      {#if dates}
        {m.course_schedule_range({ start: dates.first, target: dates.last })}<br />
        {m.course_schedule_preview_peak({
          lectures: dates.peakLectures,
          time: dates.peakMinutes > 0 ? minutesText(dates.peakMinutes) : '–',
        })}
      {:else}
        {m.course_plan_filter_unscheduled()}
      {/if}
    </dd>
  </div>
{/snippet}

{#snippet preview(scope: 'mine' | 'shared')}
  {@const next = window && previewRedistribution(units, scope, window, course.lecturePace)}
  {#if next}
    <div class="grid gap-1.5 text-xs" data-testid="redistribute-preview-{scope}">
      <p class="font-medium" data-testid="redistribute-moved-{scope}">
        {next.moved === 0
          ? m.course_schedule_preview_unchanged()
          : m.course_schedule_preview_moved({ count: next.moved })}
      </p>
      {#if next.moved > 0}
        <dl class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          {@render span(m.course_schedule_preview_now(), next.before, `redistribute-now-${scope}`)}
          {@render span(
            m.course_schedule_preview_after(),
            next.after,
            `redistribute-after-${scope}`,
          )}
        </dl>
      {/if}
    </div>
  {/if}
{/snippet}

<section class="grid gap-3 border-t pt-4" aria-labelledby="{uid}-redist">
  <h3 id="{uid}-redist" class="text-sm font-semibold">
    {m.course_schedule_redistribute_title()}
  </h3>

  <div class="grid min-w-0 gap-1.5">
    <Label for="{uid}-from">{m.course_schedule_redistribute_from()}</Label>
    <Input
      id="{uid}-from"
      type="date"
      bind:value={fromDate}
      disabled={busy}
      aria-invalid={fromError ? 'true' : undefined}
      aria-describedby={fromError ? `${uid}-from-err` : undefined}
      data-testid="schedule-from-date"
      class="sm:max-w-52 roomy:min-h-touch"
    />
    {#if fromError}
      <p
        id="{uid}-from-err"
        class="text-xs text-destructive"
        role="alert"
        data-testid="schedule-error-from"
      >
        {fromError}
      </p>
    {/if}
  </div>

  {#if course.canTrackProgress}
    <div class="grid gap-2 rounded-lg border bg-card p-3">
      <p class="text-xs text-muted-foreground">{m.course_schedule_redistribute_mine_hint()}</p>
      {@render preview('mine')}
      <div>
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={busy || course.schedule.isWritingUnit}
          data-testid="redistribute-my-schedule"
          class="roomy:min-h-touch"
          onclick={onMine}
        >
          <RefreshCwIcon class="size-3.5" aria-hidden="true" />
          {m.course_schedule_redistribute_mine()}
        </Button>
      </div>
    </div>
  {/if}

  {#if course.canEdit}
    <div class="grid gap-2 rounded-lg border bg-card p-3">
      <p class="text-xs text-muted-foreground">{m.course_schedule_redistribute_shared_hint()}</p>
      {@render preview('shared')}
      <div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={busy}
          data-testid="redistribute-shared-schedule"
          class="roomy:min-h-touch"
          onclick={onShared}
        >
          <RefreshCwIcon class="size-3.5" aria-hidden="true" />
          {m.course_schedule_redistribute_shared()}
        </Button>
      </div>
    </div>
  {/if}
</section>
