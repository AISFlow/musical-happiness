<!--
  A course's study schedule: its dates and study days (editors), what they ask of
  a learner (`SchedulePacingCard`), and dealing the units out anew, on request
  alone (`ScheduleRedistributeSection`; the shared dates are asked about again).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import CalendarClockIcon from '@lucide/svelte/icons/calendar-clock';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import XIcon from '@lucide/svelte/icons/x';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import { addDays, parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
  import { validateScheduleWindow } from '$lib/logic/course-schedule.ts';
  import {
    STUDY_DAYS_WEEKDAYS,
    STUDY_WEEKDAYS,
    type RedistributeScheduleRequest,
  } from '$lib/state/course-types.ts';
  import type { ScheduleWriteResult } from '$lib/state/course-schedule.svelte.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import {
    fieldErrorsFromBackend,
    issueMessage,
    weekdayLabel,
    type ScheduleFieldErrors,
  } from './course-schedule-labels.ts';
  import SchedulePacingCard from './SchedulePacingCard.svelte';
  import ScheduleRedistributeSection from './ScheduleRedistributeSection.svelte';

  interface Props {
    open: boolean;
    course: CourseStore;
  }

  let { open = $bindable(), course }: Props = $props();

  const uid = $props.id();
  const compact = $derived(page.stage === 'compact');
  const viewReady = $derived(course.schedule.view !== null);
  const saved = $derived(course.schedule.schedule);
  const today = $derived(course.schedule.today);
  const overdueCount = $derived(course.schedule.overdueCount);
  const busy = $derived(course.schedule.busy || !viewReady);

  let dates = $state({ startDate: '', targetDate: '' });
  let studyDays = $state(STUDY_DAYS_WEEKDAYS);
  let autoAssign = $state(true);
  let errors = $state.raw<ScheduleFieldErrors>({});
  let confirmSharedOpen = $state(false);
  let snapshotKey = '';

  /** The units are dealt out from today on, or from a start still to come. */
  const firstDay = $derived(dates.startDate > today ? dates.startDate : today);
  /** The day the reader has them dealt out from, where that is another. */
  let fromDate = $derived(firstDay);
  const dealFrom = $derived(fromDate || firstDay);
  const dealTarget = $derived(dates.targetDate || saved?.targetDate || '');

  // Snapshot store values on open, course switch, or initial view arrival so background refreshes never wipe edits.
  $effect(() => {
    const key = open ? `${course.courseId}:${viewReady}` : '';
    if (key === snapshotKey) return;
    snapshotKey = key;
    if (!open) {
      confirmSharedOpen = false;
      return;
    }
    untrack(() => {
      const current = course.schedule.schedule;
      const baseToday = course.schedule.today;
      const baseDay = parseCalendarDate(baseToday);
      dates = {
        startDate: current?.startDate ?? baseToday,
        targetDate: current?.targetDate ?? (baseDay ? addDays(baseDay, 14) : ''),
      };
      studyDays = current?.studyDays ?? STUDY_DAYS_WEEKDAYS;
      autoAssign = current === null;
      fromDate = firstDay;
      errors = {};
      if (!course.events.examsLoaded) void course.events.refreshExams();
    });
  });

  closeOnBack(
    () => open && !confirmSharedOpen,
    () => {
      open = false;
    },
  );

  function toggleDay(bit: number): void {
    studyDays ^= bit;
    errors = { ...errors, studyDays: undefined };
  }

  function validateWindow(start: string, target: string, field: 'startDate' | 'fromDate'): boolean {
    const issues = validateScheduleWindow(start, target, studyDays, field);
    const next: ScheduleFieldErrors = {};
    for (const issue of issues) next[issue.field] ??= issueMessage(issue);
    errors = next;
    return issues.length === 0;
  }

  /** Takes the answer to a write: what the server refused is told at its field. */
  function settle({ ok, error }: ScheduleWriteResult): void {
    if (ok) errors = {};
    else if (error) errors = fieldErrorsFromBackend(error);
  }

  async function saveSchedule(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!course.canEdit || busy) return;
    if (!validateWindow(dates.startDate, dates.targetDate, 'startDate')) return;
    settle(await course.schedule.saveSchedule({ ...dates, studyDays, autoAssign }));
  }

  async function clearSchedule(): Promise<void> {
    if (!course.canEdit || busy || !saved) return;
    if (await course.schedule.deleteSchedule()) errors = {};
  }

  /** What the form asks a redistribution for, its faults told where they are. */
  function resolvedRedistributeArgs(): RedistributeScheduleRequest | undefined {
    if (!dealTarget) {
      errors = { targetDate: m.course_schedule_error_target_required() };
      return undefined;
    }
    if (!validateWindow(dealFrom, dealTarget, 'fromDate')) return undefined;
    return { fromDate: dealFrom, targetDate: dealTarget, studyDays };
  }

  async function redistribute(scope: 'mine' | 'shared'): Promise<void> {
    const args = busy ? undefined : resolvedRedistributeArgs();
    if (!args) return;
    settle(
      await (scope === 'mine'
        ? course.schedule.redistributeMine(args)
        : course.schedule.redistributeShared(args)),
    );
  }

  function askRedistributeShared(): void {
    if (course.canEdit && !busy && resolvedRedistributeArgs()) confirmSharedOpen = true;
  }
</script>

{#snippet fieldError(name: string, error: string | undefined)}
  {#if error}
    <p
      id="{uid}-{name}-err"
      class="text-xs text-destructive"
      role="alert"
      data-testid="schedule-error-{name}"
    >
      {error}
    </p>
  {/if}
{/snippet}

{#snippet dateField(name: 'start' | 'target')}
  {@const field = `${name}Date` as const}
  <div class="grid min-w-0 gap-1.5">
    <Label for="{uid}-{name}">
      {name === 'start' ? m.course_schedule_start_date() : m.course_schedule_target_date()}
    </Label>
    <Input
      id="{uid}-{name}"
      type="date"
      bind:value={dates[field]}
      disabled={busy}
      aria-invalid={errors[field] ? 'true' : undefined}
      aria-describedby={errors[field] ? `${uid}-${name}-err` : undefined}
      data-testid="schedule-{name}-date"
      class="roomy:min-h-touch"
    />
    {@render fieldError(name, errors[field])}
  </div>
{/snippet}

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid="course-schedule-dialog"
    showCloseButton={false}
    class={[
      'flex flex-col gap-0 p-0',
      compact
        ? 'top-0 left-0 h-[calc(100dvh-var(--keyboard))] max-w-none translate-x-0 translate-y-0 rounded-none pt-(--safe-top) pr-(--safe-right) pb-[max(0px,var(--safe-bottom)-var(--keyboard))] pl-(--safe-left) ring-0 sm:max-w-none'
        : 'left-[calc(50%+(var(--safe-left)-var(--safe-right))/2)] max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] w-[min(32rem,calc(100%-2rem-var(--safe-left)-var(--safe-right)))] max-w-none sm:max-w-none',
    ]}
  >
    <Dialog.Header class="shrink-0 flex-row items-start gap-2 border-b py-2 pr-2 pl-4">
      <div class="min-w-0 flex-1 py-1">
        <Dialog.Title class="flex items-center gap-2 pr-0 text-base font-semibold">
          <CalendarClockIcon class="size-4 text-muted-foreground" aria-hidden="true" />
          {m.course_schedule_title()}
        </Dialog.Title>
        <Dialog.Description class="text-xs text-muted-foreground">
          {m.course_schedule_description()}
        </Dialog.Description>
      </div>
      <Dialog.Close>
        {#snippet child({ props }: { props: Record<string, unknown> })}
          <IconButton {...props} label={m.ui_close()} data-testid="close-course-schedule">
            <XIcon />
          </IconButton>
        {/snippet}
      </Dialog.Close>
    </Dialog.Header>

    <div class="grid min-h-0 flex-1 content-start gap-5 overflow-y-auto overscroll-contain p-4">
      <div
        class="flex flex-col gap-2 rounded-lg border bg-muted/40 p-3 text-xs"
        data-testid="schedule-dialog-summary"
      >
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="text-muted-foreground">
            {m.course_schedule_today_label({ today, timeZone: course.workspace.regional.timeZone })}
          </span>
          <div class="flex items-center gap-1.5">
            <span
              class="rounded-md border border-primary/30 bg-primary/10 px-1.5 py-0.5 font-medium text-primary tabular-nums"
              data-testid="schedule-dialog-today-count"
            >
              {m.course_schedule_today_count({ count: course.schedule.todayCount })}
            </span>
            <span
              class={[
                'rounded-md border px-1.5 py-0.5 font-medium tabular-nums',
                overdueCount > 0
                  ? 'border-destructive/40 bg-destructive/10 text-destructive'
                  : 'border-border bg-background text-muted-foreground',
              ]}
              data-testid="schedule-dialog-overdue-count"
            >
              {m.course_schedule_overdue_count({ count: overdueCount })}
            </span>
          </div>
        </div>
        <p
          class={overdueCount > 0 ? 'text-destructive' : 'text-muted-foreground'}
          data-testid="course-schedule-no-auto-shift"
        >
          {m.course_schedule_no_auto_shift()}
        </p>
      </div>

      {@render fieldError('general', errors.general)}

      <form class="grid gap-4" onsubmit={(event) => void saveSchedule(event)}>
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-2">
          {#if course.canEdit}
            {@render dateField('start')}
          {/if}
          {@render dateField('target')}
        </div>

        <fieldset
          class="grid min-w-0 gap-2"
          aria-describedby={errors.studyDays ? `${uid}-days-err` : undefined}
        >
          <legend class="text-sm font-medium">{m.course_schedule_study_days()}</legend>
          <div class="flex flex-wrap gap-1.5">
            {#each STUDY_WEEKDAYS as day (day.key)}
              {@const checked = (studyDays & day.bit) !== 0}
              <button
                type="button"
                aria-pressed={checked}
                disabled={busy}
                data-testid="schedule-day-{day.key}"
                class={[
                  'min-h-8 min-w-10 rounded-md border px-2.5 text-xs font-medium transition-colors roomy:min-h-touch roomy:min-w-touch',
                  checked
                    ? 'border-primary bg-primary text-primary-foreground'
                    : 'border-border bg-background text-muted-foreground hover:bg-muted',
                ]}
                onclick={() => {
                  toggleDay(day.bit);
                }}
              >
                {weekdayLabel(day.key)}
              </button>
            {/each}
          </div>
          {@render fieldError('days', errors.studyDays)}
        </fieldset>

        {#if course.canEdit}
          <label class="flex cursor-pointer items-center gap-2 text-sm roomy:min-h-touch">
            <Checkbox
              bind:checked={autoAssign}
              disabled={busy}
              data-testid="schedule-auto-assign"
            />
            <span>{m.course_schedule_auto_assign()}</span>
          </label>

          <div class="flex flex-wrap items-center gap-2">
            <Button
              type="submit"
              size="sm"
              disabled={busy}
              data-testid="schedule-save"
              class="roomy:min-h-touch"
            >
              {m.course_schedule_save()}
            </Button>
            {#if saved}
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy}
                data-testid="schedule-delete"
                class="text-destructive hover:text-destructive roomy:min-h-touch"
                onclick={() => void clearSchedule()}
              >
                <Trash2Icon class="size-3.5" aria-hidden="true" />
                {m.course_schedule_delete()}
              </Button>
            {/if}
          </div>
          {#if saved}
            <p class="text-xs text-muted-foreground">{m.course_schedule_delete_hint()}</p>
          {/if}
        {/if}
      </form>

      <SchedulePacingCard
        {course}
        from={dealFrom}
        target={dates.targetDate}
        {studyDays}
        disabled={busy}
        onTarget={(date: CalendarDate) => {
          [dates.targetDate, errors] = [date, {}];
        }}
      />

      <ScheduleRedistributeSection
        {course}
        bind:fromDate
        from={dealFrom}
        target={dealTarget}
        {studyDays}
        fromError={errors.fromDate}
        {busy}
        onMine={() => void redistribute('mine')}
        onShared={askRedistributeShared}
      />
    </div>
  </Dialog.Content>
</Dialog.Root>

<ConfirmDialog
  bind:open={confirmSharedOpen}
  title={m.course_schedule_redistribute_shared_confirm_title()}
  description={m.course_schedule_redistribute_shared_confirm_body()}
  confirmLabel={m.course_schedule_redistribute_shared_confirm_action()}
  onConfirm={() => void redistribute('shared')}
/>
