<!--
  Today's routines of the workspace, on the Today hub: one button each, a
  habit checked or unchecked in one tap, a number raised by one step, shown
  at once and sent in the order tapped (`DayWrites`); the answer to the last
  tap of a routine sets its week and streak. Nothing at all while the
  workspace has no routine, or the reader may not read them.
-->
<script lang="ts">
  import './routine-hues.css';
  import './today-routines.css';

  import { onDestroy, untrack } from 'svelte';

  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';
  import CheckIcon from '@lucide/svelte/icons/check';
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isDone } from '$lib/logic/routine-days.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import type { TodayRoutine, TodayRoutines } from '$lib/state/routine-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { DayWrites } from './day-writes.ts';
  import { amountText, weekProgressText } from './routine-text.ts';
  import { stepOf, todayMismatch, valueText } from './routine-view.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    href: string;
    onOpenAll: () => void;
    /** Reports whether the strip is loading, rendered routines, or confirmed empty. */
    onPresence?: ((state: 'loading' | 'present' | 'empty') => void) | undefined;
  }

  interface PendingTap {
    readonly workspaceId: string;
    readonly routineId: string;
    readonly today: string;
    readonly todayValue: number;
    readonly thisWeekDone: number;
  }

  let { workspace, workspaceId, href, onOpenAll, onPresence }: Props = $props();

  const locale = $derived(workspace.locale);
  const writes = new DayWrites<PendingTap>();
  const deviceToday = new DeviceToday(() => workspace.regional.timeZone);
  let strip = $state.raw<TodayRoutines | undefined>();
  let status = $state<'loading' | 'ready'>('loading');
  let loadedFor: string | undefined;
  let reloadTurn = $state(0);
  let settled = 0;
  let disposed = false;

  const presence = $derived<'loading' | 'present' | 'empty'>(
    status === 'loading' ? 'loading' : strip && strip.routines.length > 0 ? 'present' : 'empty',
  );

  onDestroy(() => {
    disposed = true;
    onPresence?.('empty');
  });

  $effect(() => {
    onPresence?.(presence);
  });

  function applyPending(answer: TodayRoutines, id: string): TodayRoutines {
    const pending = new Map(
      [...writes.tapped()]
        .filter((one) => one.workspaceId === id && one.today === answer.today)
        .map((one) => [one.routineId, one] as const),
    );
    if (pending.size === 0) return answer;
    return {
      ...answer,
      routines: answer.routines.map((one) => {
        const queued = pending.get(one.id);
        return queued
          ? { ...one, todayValue: queued.todayValue, thisWeekDone: queued.thisWeekDone }
          : one;
      }),
    };
  }

  $effect(() => {
    const load = workspace.backend.routines;
    const id = workspaceId;
    const _zone = workspace.settings.timeZone;
    const _regional = workspace.regional.timeZone;
    const _today = deviceToday.date;
    const _turn = reloadTurn;
    if (!load) {
      strip = undefined;
      status = 'ready';
      return;
    }
    untrack(() => {
      if (loadedFor !== id) {
        strip = undefined;
        status = 'loading';
        loadedFor = id;
      }
    });
    const settledAtStart = settled;
    const stop = new AbortController();
    load()
      .then((api) => api.today(id, stop.signal))
      .then(
        (answer) => {
          if (disposed || stop.signal.aborted) return;
          if (settled !== settledAtStart && strip?.today === answer.today) {
            reloadTurn += 1;
            return;
          }
          strip = applyPending(answer, id);
          status = 'ready';
          if (settled !== settledAtStart) reloadTurn += 1;
        },
        () => {
          if (!disposed && !stop.signal.aborted) {
            strip = undefined;
            status = 'ready';
          }
        },
      );
    return () => {
      stop.abort();
    };
  });

  function show(id: string, change: Partial<TodayRoutine>): void {
    if (!strip) return;
    strip = {
      ...strip,
      routines: strip.routines.map((one) => (one.id === id ? { ...one, ...change } : one)),
    };
  }

  async function tap(routine: TodayRoutine): Promise<void> {
    const load = workspace.backend.routines;
    const today = strip?.today;
    if (!load || !today) return;
    const before = routine.todayValue;
    const raw = before + stepOf(routine.targetValue);
    const value =
      routine.kind === 'check'
        ? before > 0
          ? 0
          : 1
        : Math.min(1_000_000, Math.round(raw * 100) / 100);
    const was = isDone(routine.kind, routine.targetValue, before);
    const now = isDone(routine.kind, routine.targetValue, value);
    const thisWeekDone = Math.max(0, routine.thisWeekDone + Number(now) - Number(was));
    show(routine.id, { todayValue: value, thisWeekDone });
    const id = workspaceId;
    const outcome = await writes.run(
      `${id} ${routine.id}`,
      { workspaceId: id, routineId: routine.id, today, todayValue: value, thisWeekDone },
      async () => {
        const api = await load();
        return value > 0
          ? api.putLog(id, routine.id, today, { value })
          : api.deleteLog(id, routine.id, today);
      },
    );
    settled += 1;
    if (disposed || !outcome.latest || id !== workspaceId || strip?.today !== today) return;
    if (outcome.ok) {
      const view = outcome.value;
      show(routine.id, {
        todayValue: view.todayLog?.value ?? 0,
        thisWeekDone: view.thisWeekDone,
        currentWeeklyStreak: view.currentWeeklyStreak,
      });
      if (todayMismatch(view, today)) reloadTurn += 1;
    } else {
      workspace.report('save', outcome.error);
      show(routine.id, { todayValue: before, thisWeekDone: routine.thisWeekDone });
      reloadTurn += 1;
    }
  }
</script>

{#if strip && strip.routines.length > 0}
  <section
    class="today-routines-strip routine-hues"
    aria-labelledby="today-routines"
    data-testid="today-routines"
  >
    <div class="head">
      <h2 id="today-routines">{m.routine_today_strip()}</h2>
      <a
        {href}
        onclick={(event) => {
          event.preventDefault();
          onOpenAll();
        }}
        data-testid="today-routines-all"
      >
        {m.routine_today_all()}
        <ArrowRightIcon class="size-3.5" aria-hidden="true" />
      </a>
    </div>
    <ul>
      {#each strip.routines as routine (routine.id)}
        {@const done = isDone(routine.kind, routine.targetValue, routine.todayValue)}
        <li data-hue={routine.color}>
          <button
            type="button"
            class={[done && 'done']}
            aria-pressed={routine.kind === 'check' ? done : undefined}
            aria-label={routine.kind === 'check'
              ? routine.title
              : m.routine_today_add_step({
                  title: routine.title,
                  step: amountText(stepOf(routine.targetValue), routine.unit, locale),
                  value: valueText(routine.todayValue, locale),
                  target: amountText(routine.targetValue, routine.unit, locale),
                })}
            data-testid="today-routine"
            data-routine-id={routine.id}
            onclick={() => void tap(routine)}
          >
            <span class="icon" aria-hidden="true">{routine.icon || '•'}</span>
            <span class="text">
              <span class="title">{routine.title}</span>
              <span class="meta" aria-hidden={routine.kind === 'metric'}>
                {#if routine.kind === 'metric'}
                  {valueText(routine.todayValue, locale)} / {amountText(
                    routine.targetValue,
                    routine.unit,
                    locale,
                  )}
                {:else}
                  {weekProgressText(routine.thisWeekDone, routine.targetDaysPerWeek)}
                {/if}
              </span>
            </span>
            {#if routine.kind === 'check'}
              <CheckIcon class="size-4" aria-hidden="true" />
            {:else}
              <PlusIcon class="size-4" aria-hidden="true" />
            {/if}
          </button>
        </li>
      {/each}
    </ul>
  </section>
{/if}
