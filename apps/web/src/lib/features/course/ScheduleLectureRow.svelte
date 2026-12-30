<!--
  One lecture of the schedule tab: done or not at one press, where it is in the
  course, how long it takes at the learner's pace, and for a learner of the course
  the quick ways to another day of their own (`setUnitPlannedDate`), which leave
  the shared date alone. In a space of one's own they give the lecture its one date
  (`scheduledDate`), as its page does.
-->
<script lang="ts">
  import { tick, type Snippet } from 'svelte';

  import BookmarkIcon from '@lucide/svelte/icons/bookmark';
  import CircleIcon from '@lucide/svelte/icons/circle';
  import CircleCheckIcon from '@lucide/svelte/icons/circle-check';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { STUDY_DAYS_ALL } from '$lib/logic/course-schedule.ts';
  import { parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
  import { nextStudyDay } from '$lib/logic/lecture-pacing.ts';
  import { isOwnSpace } from '$lib/state/backend.ts';
  import type { ScheduleWriteResult } from '$lib/state/course-schedule.svelte.ts';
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
  /** The date is the lecture's own, not one beside it for the reader alone. */
  const oneDate = $derived(ownSpace && course.canEdit);
  const clearLabel = $derived(
    ownSpace ? m.course_unit_planned_date_clear() : m.course_unit_my_date_clear(),
  );
  const length = $derived(lengthText(unit, course.lecturePace));
  const position = $derived(course.progress.of(unit.unitId)?.lastPosition);
  /** Every lecture's day may be about to change, or something of this one. */
  const busy = $derived(
    course.schedule.busy ||
      course.schedule.isUnitBusy(unit.unitId) ||
      course.progress.isBusy(unit.unitId),
  );
  /** The study day after the lecture's own, or after `now` for one that is overdue or has none. */
  function dayAfter(now: string): CalendarDate | undefined {
    const own = unit.effectiveDate ?? '';
    const after = parseCalendarDate(own > now ? own : now);
    return after && nextStudyDay(after, course.schedule.schedule?.studyDays ?? STUDY_DAYS_ALL);
  }
  const saved = $derived((oneDate ? unit.effectiveDate : unit.myPlannedDate) ?? '');
  /**
   * The day in the field, which is not given to the lecture as it is typed: a browser has a
   * date of every key that makes one, as the year 2 of the first of 2027.
   */
  let dateDraft = $derived(saved);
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

  /** Tells the day the lecture is on now: its row may stand elsewhere. */
  function tellDay(unitId: string, now: string | null): void {
    onMoved(
      unitId,
      now === null
        ? m.course_plan_date_cleared({ title })
        : m.learning_today_moved({ title, date: now }),
    );
  }

  /**
   * Gives the lecture its one date. A day of the reader's own, kept from elsewhere (Today),
   * would hide it, and is cleared first: where only one of the two is written, the day shown is
   * the lecture's date still.
   */
  async function giveOneDate(unitId: string, date: string | null): Promise<ScheduleWriteResult> {
    const { myPlannedDate, scheduledDate } = unit;
    if (myPlannedDate !== null) {
      const cleared = await course.schedule.setUnitPlannedDate(unitId, null);
      if (!cleared.ok) return cleared;
    }
    const given = await course.schedule.patchUnitMeta(unitId, { scheduledDate: date });
    if (given.ok || myPlannedDate === null) return given;
    // Cleared, the lecture went to the date it has, and this row with its alert may be gone.
    tellDay(unitId, scheduledDate);
    if (given.error) course.workspace.report('save', given.error);
    return { ok: false };
  }

  async function plan(date: string | null): Promise<boolean> {
    if (busy) return false;
    const { unitId, scheduledDate } = unit;
    const isOne = oneDate;
    const { ok, error } = await (isOne
      ? giveOneDate(unitId, date)
      : course.schedule.setUnitPlannedDate(unitId, date));
    refused = error !== undefined;
    if (ok) tellDay(unitId, isOne ? date : (date ?? scheduledDate));
    return ok;
  }

  /** Gives the lecture a day counted from today: the day it is now, however long ago this was drawn. */
  async function planFrom(dayOf: (now: CalendarDate) => CalendarDate | undefined): Promise<void> {
    if (busy) return;
    const now = await course.schedule.currentToday();
    const date = now && dayOf(now);
    if (date) await plan(date);
  }

  /** Puts the field back to the day the lecture has, half a date typed in it as well. */
  function putBack(input: HTMLInputElement): void {
    dateDraft = saved;
    input.value = saved;
  }

  /** Gives the lecture the day in the field, once it is done with: put back where it is not taken. */
  async function giveTyped(input: HTMLInputElement): Promise<boolean> {
    if (dateDraft === saved) return true;
    if (await plan(dateDraft)) return true;
    putBack(input);
    return false;
  }

  /** Nothing in the field is no wish to have no day: there is a button for that. */
  function leaveDate(input: HTMLInputElement): void {
    if (parseCalendarDate(dateDraft)) void giveTyped(input);
    else putBack(input);
  }

  async function enterDate(event: KeyboardEvent, input: HTMLInputElement): Promise<void> {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    if (!parseCalendarDate(dateDraft) || (await giveTyped(input))) return;
    // The field was off while it was asked, which took the focus from it.
    await tick();
    if (document.activeElement === document.body) input.focus();
  }
</script>

{#snippet move(text: string, label: string, testId: string, isOff: boolean, onclick: () => void)}
  <Button
    type="button"
    variant="outline"
    size="sm"
    class="h-7 px-2 text-xs roomy:min-h-touch roomy:min-w-touch"
    aria-label={label}
    disabled={busy || isOff}
    data-testid={testId}
    {onclick}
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
            today === '',
            () => void planFrom((now) => now),
          )}
        {/if}
        {@render move(
          m.course_plan_next_day(),
          m.course_plan_next_day_label({ title }),
          'plan-next-day',
          dayAfter(today) === undefined,
          () => void planFrom(dayAfter),
        )}
        <Input
          type="date"
          class="h-7 w-auto text-xs roomy:min-h-touch"
          aria-label={ownSpace
            ? `${title}: ${m.course_unit_planned_date()}`
            : m.course_plan_my_date({ title })}
          aria-invalid={refused ? 'true' : undefined}
          disabled={busy}
          bind:value={dateDraft}
          data-testid="plan-my-date"
          onkeydown={(event: KeyboardEvent & { currentTarget: HTMLInputElement }) =>
            void enterDate(event, event.currentTarget)}
          onblur={(event: FocusEvent & { currentTarget: HTMLInputElement }) => {
            leaveDate(event.currentTarget);
          }}
        />
        {#if saved !== ''}
          {@render move(
            clearLabel,
            `${title}: ${clearLabel}`,
            'plan-clear-date',
            false,
            () => void plan(null),
          )}
        {/if}
      {/if}
      {@render timer?.(unit.unitId)}
    </div>
    {#if refused}
      <p class="text-xs text-destructive" role="alert">{m.course_schedule_error_date()}</p>
    {/if}
  </div>
</li>
