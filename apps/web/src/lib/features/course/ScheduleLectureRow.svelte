<!--
  One lecture of the schedule tab: done or not at one press, where it is in the
  course, how long it takes at the learner's pace, and for a learner of the course
  the quick ways to another day of their own (`setUnitPlannedDate`), which leave
  the shared date alone.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  import BookmarkIcon from '@lucide/svelte/icons/bookmark';
  import CircleIcon from '@lucide/svelte/icons/circle';
  import CircleCheckIcon from '@lucide/svelte/icons/circle-check';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { STUDY_DAYS_ALL } from '$lib/logic/course-schedule.ts';
  import { parseCalendarDate } from '$lib/logic/dates.ts';
  import { nextStudyDay } from '$lib/logic/lecture-pacing.ts';
  import { isOwnSpace } from '$lib/state/backend.ts';
  import type { ScheduledUnit } from '$lib/state/course-types.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { lengthText } from './course-schedule-export.ts';

  interface Props {
    course: CourseStore;
    unit: ScheduledUnit;
    /** The title of its chapter; empty for a lecture in none. */
    chapter: string;
    href: string;
    onOpen: (unitId: string) => void;
    /** The row may stand elsewhere now, or nowhere: `told` says what became of the lecture. */
    onMoved: (unitId: string, told: string) => void;
    timer?: Snippet<[string]> | undefined;
  }

  let { course, unit, chapter, href, onOpen, onMoved, timer }: Props = $props();

  const title = $derived(unit.title || m.course_unit_untitled());
  const today = $derived(course.schedule.today);
  /** In a space of one's own there is one date, and no other to tell it from. */
  const ownSpace = $derived(isOwnSpace(course.workspace.info));
  const clearLabel = $derived(
    ownSpace ? m.course_unit_planned_date_clear() : m.course_unit_my_date_clear(),
  );
  const length = $derived(lengthText(unit, course.lecturePace));
  const position = $derived(course.progress.of(unit.unitId)?.lastPosition);
  const busy = $derived(
    course.schedule.isUnitBusy(unit.unitId) || course.progress.isBusy(unit.unitId),
  );
  /** The study day after the lecture's own, or after today for one that is overdue or has none. */
  const next = $derived.by(() => {
    const own = unit.effectiveDate ?? '';
    const after = parseCalendarDate(own > today ? own : today);
    return after && nextStudyDay(after, course.schedule.schedule?.studyDays ?? STUDY_DAYS_ALL);
  });
  let refused = $state(false);

  function openLink(event: MouseEvent): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpen(unit.unitId);
  }

  async function toggle(): Promise<void> {
    const { unitId, completed } = unit;
    if (!(await course.toggleUnitComplete(unitId))) return;
    const now = completed ? m.course_unit_incomplete() : m.course_unit_completed();
    onMoved(unitId, `${title}: ${now}`);
  }

  async function plan(date: string | null): Promise<boolean> {
    const { unitId, scheduledDate } = unit;
    const { ok, error } = await course.schedule.setUnitPlannedDate(unitId, date);
    refused = error !== undefined;
    if (ok) {
      const now = date ?? scheduledDate ?? m.course_plan_filter_unscheduled();
      onMoved(unitId, m.learning_today_moved({ title, date: now }));
    }
    return ok;
  }

  /** The day picked in the row: put back as it was where it is not taken. */
  async function typed(input: HTMLInputElement): Promise<void> {
    if (!(await plan(input.value || null))) input.value = unit.myPlannedDate ?? '';
  }
</script>

{#snippet move(text: string, label: string, testId: string, date: string | null | undefined)}
  <Button
    type="button"
    variant="outline"
    size="sm"
    class="h-7 px-2 text-xs roomy:min-h-touch roomy:min-w-touch"
    aria-label={label}
    disabled={busy || date === undefined}
    data-testid={testId}
    onclick={() => {
      if (date !== undefined) void plan(date);
    }}
  >
    {text}
  </Button>
{/snippet}

<li
  data-testid="plan-lecture"
  data-unit={unit.unitId}
  data-completed={unit.completed ? 'true' : 'false'}
  class="flex items-start gap-3 rounded-lg border bg-card px-3 py-2.5 transition-colors hover:bg-muted/40"
>
  {#if course.canTrackProgress}
    <button
      type="button"
      disabled={busy}
      aria-label={unit.completed
        ? m.course_plan_reopen({ title })
        : m.learning_today_complete({ title })}
      data-testid="plan-lecture-complete"
      class={[
        'mt-0.5 grid size-7 shrink-0 place-items-center rounded-md hover:bg-muted hover:text-primary disabled:opacity-50 roomy:size-touch',
        unit.completed ? 'text-primary' : 'text-muted-foreground',
      ]}
      onclick={() => void toggle()}
    >
      {#if unit.completed}
        <CircleCheckIcon class="size-4.5" aria-hidden="true" />
      {:else}
        <CircleIcon class="size-4.5" aria-hidden="true" />
      {/if}
    </button>
  {/if}

  <div class="flex min-w-0 flex-1 flex-col gap-1">
    <div class="flex flex-wrap items-center gap-1.5 text-xs">
      {#if chapter !== ''}
        <span
          class="inline-flex max-w-full items-center gap-1 rounded bg-muted px-1.5 py-0.5 text-xs font-medium text-muted-foreground"
        >
          <span class="truncate">{chapter}</span>
        </span>
      {/if}
      {#if unit.effectiveDate !== null && !ownSpace}
        <span
          class="rounded border border-border bg-background px-1.5 py-0.5 text-[0.6875rem] text-muted-foreground"
          data-testid="plan-lecture-date-kind"
        >
          {unit.myPlannedDate === null
            ? m.course_plan_shared_date()
            : m.course_unit_my_date_personal()}
        </span>
      {/if}
      {#if unit.overdue}
        <span class="font-medium text-destructive">{m.course_unit_badge_overdue()}</span>
      {/if}
    </div>
    <a
      {href}
      class="flex min-w-0 items-center text-sm font-medium text-foreground outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring roomy:min-h-touch"
      data-testid="plan-lecture-title"
      onclick={openLink}
    >
      <span class="min-w-0 break-words">{title}</span>
    </a>
    <div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground tabular-nums">
      {#if length !== ''}<span data-testid="plan-lecture-length">{length}</span>{/if}
      {#if position}
        <span class="flex min-w-0 items-center gap-1" data-testid="plan-lecture-position">
          <BookmarkIcon class="size-3.5 shrink-0" aria-hidden="true" />
          <span class="sr-only">{m.course_last_position_label()}</span>
          <span class="truncate">{position}</span>
        </span>
      {/if}
    </div>

    <div class="flex flex-wrap items-center gap-1.5" data-print-hide>
      {#if course.canTrackProgress && !unit.completed}
        {#if unit.effectiveDate !== today}
          {@render move(
            m.course_plan_to_today(),
            m.course_plan_to_today_label({ title }),
            'plan-to-today',
            today,
          )}
        {/if}
        {@render move(
          m.course_plan_next_day(),
          m.course_plan_next_day_label({ title }),
          'plan-next-day',
          next,
        )}
        <Input
          type="date"
          class="h-7 w-auto text-xs roomy:min-h-touch"
          aria-label={m.course_plan_my_date({ title })}
          aria-invalid={refused ? 'true' : undefined}
          disabled={busy}
          value={unit.myPlannedDate ?? ''}
          data-testid="plan-my-date"
          onchange={(event: Event & { currentTarget: HTMLInputElement }) =>
            void typed(event.currentTarget)}
        />
        {#if unit.myPlannedDate !== null}
          {@render move(clearLabel, `${title}: ${clearLabel}`, 'plan-clear-date', null)}
        {/if}
      {/if}
      {@render timer?.(unit.unitId)}
    </div>
    {#if refused}
      <p class="text-xs text-destructive" role="alert">{m.course_schedule_error_date()}</p>
    {/if}
  </div>
</li>
