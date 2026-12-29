<!--
  Workspace "Today's learning" screen (`/w/<workspace>/learning/today`):
  shows the learner's incomplete overdue units (oldest first, explicitly noting
  no automatic shifting) and incomplete units due today across enrolled live
  courses, with direct unit navigation and one-click completion. Where they are
  of two courses or more, one course can be picked and shown alone.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import AlertCircleIcon from '@lucide/svelte/icons/alert-circle';
  import BookOpenIcon from '@lucide/svelte/icons/book-open';
  import CalendarCheckIcon from '@lucide/svelte/icons/calendar-check';
  import CircleIcon from '@lucide/svelte/icons/circle';
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LearningTodayItem } from '$lib/state/course-types.ts';
  import type { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { formatAmount } from './course-schedule-labels.ts';
  import { amountTotals, coursePaces, type CoursePace } from './learning-pace.ts';

  interface Props {
    store: LearningTodayStore;
    workspaceId: string;
    timeZone: string;
    unitHref: (item: LearningTodayItem) => string;
    onOpenUnit: (item: LearningTodayItem) => void;
    onRefresh: () => void;
    /** A unit was completed from the list. */
    onChanged?: (() => void) | undefined;
    /** Rendered inside `TodayHubPage`'s tab panel without outer scroll or duplicate heading. */
    embedded?: boolean;
  }

  let {
    store,
    workspaceId,
    timeZone,
    unitHref,
    onOpenUnit,
    onRefresh,
    onChanged,
    embedded = false,
  }: Props = $props();

  const uid = $props.id();
  const totalCount = $derived(store.overdueUnits.length + store.todayUnits.length);
  const courses = $derived(coursePaces(store.overdueUnits, store.todayUnits));
  let picked = $state<string | undefined>();
  /** The course shown alone: `picked` while it has units among others that have some. */
  const course = $derived(
    courses.length > 1 && courses.some((one) => one.courseId === picked) ? picked : undefined,
  );
  // Once a refresh or the last unit ticked off leaves it nothing to show alone, it is let go
  // of: a unit it is given later does not hide the other courses again.
  $effect(() => {
    if (picked !== undefined && course === undefined) picked = undefined;
  });
  const ofCourse = (item: LearningTodayItem): boolean =>
    course === undefined || item.courseId === course;
  const overdueUnits = $derived(store.overdueUnits.filter(ofCourse));
  const todayUnits = $derived(store.todayUnits.filter(ofCourse));
  const amounts = $derived(
    amountTotals([...overdueUnits, ...todayUnits])
      .map(({ unit, total }) => formatAmount(total, unit))
      .join(' · '),
  );

  const countsOf = ({ overdue, today }: CoursePace): string =>
    [
      overdue > 0 ? m.course_schedule_overdue_count({ count: overdue }) : '',
      today > 0 ? m.course_schedule_today_count({ count: today }) : '',
    ]
      .filter(Boolean)
      .join(' · ');

  let rootEl = $state<HTMLElement | null>(null);
  let announcement = $state('');

  function openLink(event: MouseEvent, item: LearningTodayItem): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpenUnit(item);
  }

  async function completeItem(item: LearningTodayItem): Promise<void> {
    const title = item.title || m.course_unit_untitled();
    const ok = await store.completeUnit(item, workspaceId);
    if (!ok) return;
    onChanged?.();
    announcement = `${title}: ${m.course_unit_completed()}`;
    await tick();
    const nextButton = rootEl?.querySelector<HTMLElement>('[data-testid="learning-item-complete"]');
    (nextButton ?? rootEl)?.focus();
  }
</script>

{#snippet courseChip(id: string | undefined, name: string, counts: string)}
  <button
    type="button"
    aria-pressed={course === id}
    data-testid="learning-course-chip"
    data-course={id ?? 'all'}
    class={[
      'chip min-h-8 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
      course === id
        ? 'border-foreground bg-foreground text-background'
        : 'border-border bg-background text-muted-foreground hover:bg-muted',
    ]}
    onclick={() => {
      picked = id;
    }}
  >
    <span class="truncate">{name}</span>
    {#if counts !== ''}<span class="counts tabular-nums">{counts}</span>{/if}
  </button>
{/snippet}

{#snippet unitRow(item: LearningTodayItem, kind: 'overdue' | 'today')}
  {@const amountText = formatAmount(item.amount, item.amountUnit)}
  {@const unitTitle = item.title || m.course_unit_untitled()}
  {@const courseTitle = item.courseTitle || m.course_untitled()}
  {@const busy = store.isCompleting(item.unitId)}
  <li
    data-testid="learning-{kind}-item"
    data-unit={item.unitId}
    class="flex items-start gap-3 rounded-lg border bg-card px-3 py-2.5 transition-colors hover:bg-muted/40"
  >
    <button
      type="button"
      disabled={busy}
      aria-label={m.learning_today_complete({ title: unitTitle })}
      data-testid="learning-item-complete"
      class="mt-0.5 grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-muted hover:text-primary disabled:opacity-50 roomy:size-touch"
      onclick={() => void completeItem(item)}
    >
      <CircleIcon class="size-4.5" aria-hidden="true" />
    </button>

    <a
      href={unitHref(item)}
      class="flex min-w-0 flex-1 flex-col gap-1 outline-none focus-visible:ring-2 focus-visible:ring-ring"
      onclick={(event) => {
        openLink(event, item);
      }}
    >
      <div class="flex flex-wrap items-center gap-1.5">
        <span
          class="inline-flex max-w-full items-center gap-1 rounded bg-muted px-1.5 py-0.5 text-xs font-medium text-muted-foreground"
        >
          <BookOpenIcon class="size-3 shrink-0" aria-hidden="true" />
          <span class="truncate">{courseTitle}</span>
        </span>
        {#if item.myPlannedDate !== null}
          <span
            class="rounded border border-border bg-background px-1.5 py-0.5 text-[0.6875rem] text-muted-foreground"
            data-testid="learning-item-personal"
          >
            {m.course_unit_my_date_personal()}
          </span>
        {/if}
      </div>

      <span class="truncate text-sm font-medium text-foreground" data-testid="learning-item-title">
        {unitTitle}
      </span>

      <div class="flex flex-wrap items-center gap-2 text-xs tabular-nums">
        <span
          class={['font-medium', kind === 'overdue' ? 'text-destructive' : 'text-primary']}
          data-testid="learning-item-date"
        >
          {item.effectiveDate}
        </span>
        {#if amountText !== ''}
          <span
            class="rounded bg-muted px-1.5 py-0.5 text-muted-foreground"
            data-testid="learning-item-amount"
          >
            {amountText}
          </span>
        {/if}
      </div>
    </a>
  </li>
{/snippet}

<div
  bind:this={rootEl}
  tabindex="-1"
  class={['outline-none', !embedded && 'h-full overflow-y-auto overscroll-contain']}
  data-testid="learning-today-view"
>
  <p class="sr-only" role="status" aria-live="polite">{announcement}</p>
  <div
    class={['learning-wrap flex w-full flex-col gap-5', !embedded && 'mx-auto px-4 py-5 sm:px-6']}
  >
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        {#if !embedded}
          <h2 class="text-xl font-semibold tracking-tight sm:text-2xl">
            {m.learning_today_title()}
          </h2>
        {/if}
        <p class={[!embedded && 'mt-0.5', 'text-sm text-muted-foreground']}>
          {m.learning_today_subtitle()}
        </p>
        {#if store.today}
          <p class="mt-1 text-xs text-muted-foreground" data-testid="learning-today-date">
            {m.course_schedule_today_label({ today: store.today, timeZone })}
          </p>
        {/if}
      </div>
      <div class="flex items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          class="gap-1.5 roomy:min-h-touch"
          disabled={store.status === 'loading'}
          data-testid="learning-today-refresh"
          onclick={onRefresh}
        >
          <RefreshCwIcon class="size-3.5" aria-hidden="true" />
          {m.learning_today_refresh()}
        </Button>
      </div>
    </div>

    {#if store.status === 'ready'}
      <div class="flex flex-wrap items-center gap-2 text-xs">
        <span
          class={[
            'inline-flex items-center rounded-md border px-2 py-1 font-medium tabular-nums',
            store.overdueUnits.length > 0
              ? 'border-destructive/40 bg-destructive/10 text-destructive'
              : 'border-border bg-muted/60 text-muted-foreground',
          ]}
          data-testid="learning-today-overdue-summary"
        >
          {m.course_schedule_overdue_count({ count: store.overdueUnits.length })}
        </span>
        <span
          class={[
            'inline-flex items-center rounded-md border px-2 py-1 font-medium tabular-nums',
            store.todayUnits.length > 0
              ? 'border-primary/30 bg-primary/10 text-primary'
              : 'border-border bg-muted/60 text-muted-foreground',
          ]}
          data-testid="learning-today-due-summary"
        >
          {m.course_schedule_today_count({ count: store.todayUnits.length })}
        </span>
      </div>
    {/if}

    {#if (store.status === 'idle' || store.status === 'loading') && totalCount === 0}
      <div class="grid gap-2.5" role="status" data-testid="learning-today-skeleton">
        <span class="sr-only">{m.app_loading()}</span>
        {#each [0, 1, 2] as slot (slot)}
          <div class="grid animate-pulse gap-2 rounded-lg border p-3.5" aria-hidden="true">
            <div class="h-4 w-24 rounded bg-muted"></div>
            <div class="h-4 w-48 rounded bg-muted"></div>
          </div>
        {/each}
      </div>
    {:else if store.status === 'failed'}
      <div class="flex flex-col items-center gap-3 py-10 text-center">
        <p class="text-sm text-muted-foreground" role="alert">{m.app_problem_load()}</p>
        <Button variant="outline" size="sm" class="roomy:min-h-touch" onclick={onRefresh}>
          {m.app_retry()}
        </Button>
      </div>
    {:else if totalCount === 0}
      <div
        data-testid="learning-today-empty"
        class="flex flex-col items-center gap-2 rounded-xl border border-dashed py-12 text-center"
      >
        <CalendarCheckIcon class="size-8 text-muted-foreground/70" aria-hidden="true" />
        <p class="text-sm font-medium text-foreground">{m.learning_today_empty()}</p>
        <p class="max-w-sm text-xs text-muted-foreground">{m.learning_today_empty_hint()}</p>
      </div>
    {:else}
      {#if courses.length > 1 || amounts !== ''}
        <div class="flex flex-wrap items-center gap-2" data-testid="learning-pace">
          {#if courses.length > 1}
            <div
              class="flex min-w-0 flex-wrap items-center gap-1.5"
              role="group"
              aria-label={m.learning_today_course_filter()}
            >
              {@render courseChip(undefined, m.learning_today_all_courses(), '')}
              {#each courses as pace (pace.courseId)}
                {@render courseChip(
                  pace.courseId,
                  pace.courseTitle || m.course_untitled(),
                  countsOf(pace),
                )}
              {/each}
            </div>
          {/if}
          {#if amounts !== ''}
            <span
              class="rounded-md border px-2 py-1 text-xs font-medium text-muted-foreground tabular-nums"
              data-testid="learning-pace-amounts"
            >
              {m.learning_today_amounts({ amounts })}
            </span>
          {/if}
        </div>
      {/if}

      <div
        class="learning-sections"
        data-split={overdueUnits.length > 0 && todayUnits.length > 0 ? 'true' : 'false'}
      >
        {#if overdueUnits.length > 0}
          <section
            class="flex flex-col gap-2.5"
            aria-labelledby="{uid}-overdue-heading"
            data-testid="learning-overdue-section"
          >
            <div class="flex flex-col gap-0.5">
              <h3
                id="{uid}-overdue-heading"
                class="flex items-center gap-1.5 text-sm font-medium text-destructive"
              >
                <AlertCircleIcon class="size-4 shrink-0" aria-hidden="true" />
                {m.learning_today_overdue_heading()} ({overdueUnits.length})
              </h3>
              <p class="text-xs text-muted-foreground" data-testid="learning-overdue-hint">
                {m.learning_today_overdue_hint()}
              </p>
            </div>
            <ul class="flex flex-col gap-2">
              {#each overdueUnits as item (item.unitId)}
                {@render unitRow(item, 'overdue')}
              {/each}
            </ul>
          </section>
        {/if}

        {#if todayUnits.length > 0}
          <section
            class="flex flex-col gap-2.5"
            aria-labelledby="{uid}-today-heading"
            data-testid="learning-today-section"
          >
            <h3
              id="{uid}-today-heading"
              class="flex items-center gap-1.5 text-sm font-medium text-foreground"
            >
              <CalendarCheckIcon class="size-4 shrink-0 text-primary" aria-hidden="true" />
              {m.learning_today_today_heading()} ({todayUnits.length})
            </h3>
            <ul class="flex flex-col gap-2">
              {#each todayUnits as item (item.unitId)}
                {@render unitRow(item, 'today')}
              {/each}
            </ul>
          </section>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .learning-wrap {
    max-width: 56rem;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    max-width: 100%;
  }

  .counts {
    flex: none;
  }

  .learning-sections {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1.25rem;
    align-items: start;
  }

  @media (min-width: 90rem) {
    .learning-wrap {
      max-width: 90rem;
    }

    .learning-sections[data-split='true'] {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 1.5rem;
    }
  }
</style>
