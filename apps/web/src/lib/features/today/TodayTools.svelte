<!--
  The tools of the hub of today, over its lists: the plan of the day, the focus
  timer and the review of a week or a month. Each is a button until it is
  wanted, and its code is fetched then; the plan of a day that has one and a
  timer that is under way open by themselves.

  All three are of the workspace the reader is in. Where none is open (its
  space is locked) there is only the timer, which is the reader's own.
-->
<script module lang="ts">
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const plannerChunk = new LazyChunk(() => import('./DayPlanner.svelte'));
  const timerChunk = new LazyChunk(() => import('./FocusTimer.svelte'));
  const reviewChunk = new LazyChunk(() => import('./ReviewDialog.svelte'));
</script>

<script lang="ts">
  import './today-tools.css';

  import CalendarClockIcon from '@lucide/svelte/icons/calendar-clock';
  import NotebookPenIcon from '@lucide/svelte/icons/notebook-pen';
  import TimerIcon from '@lucide/svelte/icons/timer';

  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import LazySurface from '$lib/components/lazy-dialog/LazySurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PlanItem } from '$lib/logic/today-plan-items.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import type { TodayHubStore } from '$lib/state/today-hub.svelte.ts';
  import { isOpen } from '$lib/state/workspace-entry.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { DayPlan } from './day-plan.svelte.ts';
  import { focusSession } from './focus-session.svelte.ts';
  import { countdown } from './focus-text.ts';
  import { TodayItems } from './today-items.svelte.ts';

  interface Props {
    store: TodayHubStore;
    /** Opens an entry of a journal of the workspace: the review just saved. */
    onOpenEntry: (journalId: string, entryId: string) => void;
    /** Goes up as a routine is tapped on the hub: what is logged of today changes with it. */
    routineTaps?: number;
  }

  let { store, onOpenEntry, routineTaps = 0 }: Props = $props();

  const uid = $props.id();
  const workspace = $derived(store.workspace);
  const deviceToday = new DeviceToday(() => workspace.regional.timeZone);
  const here = $derived(workspace.info && isOpen(workspace.info) ? workspace.info.id : undefined);
  const userId = $derived(workspace.me?.id);
  const plan = $derived(
    here && userId ? new DayPlan({ userId, workspaceId: here, date: deviceToday.date }) : undefined,
  );
  const items = $derived(here ? new TodayItems(store, here, deviceToday.date) : undefined);
  const session = $derived(focusSession(workspace));

  /** Opened or closed by the reader; until then each is open where it has something to show. */
  let planOpen = $state<boolean>();
  let timerOpen = $state<boolean>();
  let reviewing = $state(false);

  const showsPlan = $derived(plan !== undefined && (planOpen ?? plan.startedPlanned));
  const underWay = $derived(session !== undefined && session.state.status !== 'idle');
  const showsTimer = $derived(session !== undefined && (timerOpen ?? underWay));

  $effect(() => plan?.follow());
  $effect(() => session?.attach());
  $effect(() => {
    if (showsPlan) plannerChunk.ensure();
  });
  $effect(() => {
    if (!showsTimer) return;
    timerChunk.ensure();
    // One that opened as it was under way stays, to say that it is over.
    timerOpen = true;
  });

  /** Today's list was read again, or a routine tapped: so are the routines, once something shows them. */
  $effect(() => {
    const current = items;
    if (!store.data || !current || !(showsPlan || showsTimer)) return;
    const stop = new AbortController();
    void current.readRoutines(stop.signal, routineTaps);
    return () => {
      stop.abort();
    };
  });

  function focusOn(item: PlanItem): void {
    timerOpen = true;
    void session?.focusOn(item.target, item.title);
  }
</script>

{#if session}
  <section
    class="today-tools"
    aria-label={m.today_tools()}
    data-print-hide
    data-testid="today-tools"
  >
    <div class="flex flex-wrap items-center gap-2">
      {#if plan}
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          aria-expanded={showsPlan}
          aria-controls="{uid}-plan"
          data-testid="today-tool-plan"
          onclick={() => {
            planOpen = !showsPlan;
          }}
        >
          <CalendarClockIcon class="size-4" aria-hidden="true" />
          {m.today_plan_title()}
        </Button>
      {/if}
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        aria-expanded={showsTimer}
        aria-controls="{uid}-timer"
        data-testid="today-tool-timer"
        onclick={() => {
          timerOpen = !showsTimer;
        }}
      >
        <TimerIcon class="size-4" aria-hidden="true" />
        {m.pomodoro_title()}
        {#if underWay && !showsTimer}
          <span class="tabular-nums" data-testid="today-tool-clock">
            {countdown(session.remainingMs)}
          </span>
        {/if}
      </Button>
      {#if here}
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          aria-haspopup="dialog"
          data-testid="today-tool-review"
          onclick={() => {
            reviewing = true;
          }}
        >
          <NotebookPenIcon class="size-4" aria-hidden="true" />
          {m.review_write()}
        </Button>
      {/if}
    </div>
    {#if showsPlan || showsTimer}
      <div class="today-tools-panels" data-both={showsPlan && showsTimer ? '' : undefined}>
        {#if showsPlan && plan && items}
          <div class="today-tool" id="{uid}-plan">
            <LazySurface chunk={plannerChunk}>
              {#snippet children(DayPlanner)}
                <DayPlanner {workspace} {plan} {items} onFocus={focusOn} />
              {/snippet}
            </LazySurface>
          </div>
        {/if}
        {#if showsTimer}
          <div class="today-tool" id="{uid}-timer">
            <LazySurface chunk={timerChunk}>
              {#snippet children(FocusTimer)}
                <FocusTimer {session} items={items?.list ?? []} />
              {/snippet}
            </LazySurface>
          </div>
        {/if}
      </div>
    {/if}
  </section>

  {#if here}
    <LazyDialog chunk={reviewChunk} bind:open={reviewing}>
      {#snippet children(ReviewDialog)}
        <ReviewDialog bind:open={reviewing} {workspace} today={deviceToday.date} {onOpenEntry} />
      {/snippet}
    </LazyDialog>
  {/if}
{/if}
