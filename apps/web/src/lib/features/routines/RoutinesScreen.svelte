<!--
  The routines of a workspace (`/w/{workspaceId}/routines`): the reader's
  habits and metrics as cards (RoutineCard.svelte), those archived listed
  under them to bring back, and in a shared workspace the team's challenge
  beside them on a wide page and under them otherwise. A new routine, a
  change and a day are edited over the page (RoutineEditor, RoutineDayEditor).
  The reader's days are saved as a CSV file to look back on (routine-csv.ts).
  Their plan of today and focus timer are the page's to give (`loop`), and what
  came of asking for either is said at the foot of the screen.
  The team docks beside the cards once the page is wide, and the cards stand
  in two columns once there is room beside it: measured, not queried, so the
  app's stylesheet gains no rule for it.
-->
<script lang="ts">
  import './routine-hues.css';

  import { onDestroy, untrack } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';

  import FileDownIcon from '@lucide/svelte/icons/file-down';
  import PlusIcon from '@lucide/svelte/icons/plus';

  import DelayedPoliteNotice from '$lib/components/wait-notice/DelayedPoliteNotice.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { displayTime } from '$lib/logic/format.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import type { RoutineView } from '$lib/state/routine-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import RoutineCard from './RoutineCard.svelte';
  import RoutineDayEditor from './RoutineDayEditor.svelte';
  import RoutineEditor from './RoutineEditor.svelte';
  import RoutineTeamPanel from './RoutineTeamPanel.svelte';
  import { logged, saveRoutineCsv } from './routine-csv.ts';
  import type { RoutineLoop } from './routine-loop.ts';
  import { RoutinesStore } from './routines.svelte.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    /** The reader's own day, where they have one here. */
    loop?: RoutineLoop | undefined;
  }

  let { workspace, workspaceId, loop }: Props = $props();

  /** Pixels: where the team docks, its column with the gap, and where cards scale to 2–3 cols. */
  const TEAM_DOCKS_AT = 1100;
  const TEAM_WIDTH = 336;
  const TWO_COLUMNS_AT = 780;
  const THREE_COLUMNS_AT = 1220;
  /** How long what came of a press is said, in milliseconds. */
  const SAID_MS = 8000;

  // The screen is made anew for another workspace or reader (`RoutinesPage` keys it).
  // svelte-ignore state_referenced_locally
  const store = new RoutinesStore(workspace, workspaceId);
  void store.load();
  onDestroy(() => {
    store.dispose();
    gone = true;
    clearTimeout(silence);
  });
  nameWindow(() => [m.routine_title()]);

  const locale = $derived(workspace.locale);
  let editing = $state(false);
  let edited = $state<RoutineView | undefined>();
  let opener: HTMLElement | undefined;
  let dayOpen = $state(false);
  let day = $state<{ routineId: string; date: string } | undefined>();
  let dayOpener: HTMLElement | SVGElement | undefined;

  const deviceToday = new DeviceToday(() => workspace.regional.timeZone);
  let lastDayKey: string | undefined;
  $effect(() => {
    const key = `${workspace.settings.timeZone}|${workspace.regional.timeZone}|${deviceToday.date}`;
    untrack(() => {
      if (lastDayKey !== undefined && lastDayKey !== key) void store.load();
      lastDayKey = key;
    });
  });

  const list = $derived(store.list);
  const active = $derived(list?.routines.filter((one) => !one.archivedAt) ?? []);
  const archived = $derived(list?.routines.filter((one) => one.archivedAt) ?? []);
  const dayRoutine = $derived(day && store.routine(day.routineId));
  /** The width of the page's content, measured. */
  let width = $state(0);
  const teamed = $derived(Boolean(list?.shared) && active.length > 0);
  const docked = $derived(teamed && width >= TEAM_DOCKS_AT);
  const cardsWidth = $derived(docked ? width - TEAM_WIDTH : width);
  const threeColumns = $derived(cardsWidth >= THREE_COLUMNS_AT);
  const twoColumns = $derived(!threeColumns && cardsWidth >= TWO_COLUMNS_AT);

  function edit(routine: RoutineView | undefined, from: HTMLElement): void {
    edited = routine;
    opener = from;
    editing = true;
  }

  let said = $state('');
  let silence: ReturnType<typeof setTimeout> | undefined;
  let gone = false;

  /** Says `text` for a while; what was waited for past the end of the screen is said to nobody. */
  function say(text: string): void {
    if (gone) return;
    said = text;
    clearTimeout(silence);
    silence = setTimeout(() => {
      said = '';
    }, SAID_MS);
  }

  /**
   * When each routine that waits for its turn at the plan was pressed, the oldest first: another
   * tab may be at it, for seconds even. Each day has its own, as it has its own plan: a wait for
   * the day before is none of today's.
   */
  const waitsOf = (_day: string) => new SvelteMap<string, number>();
  // By itself: `date` is read anew each time the page is shown again, on the same day too.
  const planDay = $derived(deviceToday.date);
  const waits = $derived(waitsOf(planDay));

  async function planToday(
    { id, title }: RoutineView,
    { onPlanToday }: RoutineLoop,
  ): Promise<void> {
    const begun = waits; // the day's own, for this one to end there past midnight too
    if (begun.has(id)) return;
    begun.set(id, performance.now());
    // Taken away first: the same words said again are heard again.
    said = '';
    try {
      const planned = await onPlanToday(id);
      // Said of the day it was asked on: what came of it is no news of the next one's plan.
      if (begun !== waits) return;
      if (planned === 'no-room') say(m.today_plan_no_room({ title }));
      else if (planned === 'refused') say(m.today_plan_not_saved());
      else {
        const { timeZone, hourCycle } = workspace.regional;
        const time = displayTime(planned.at, { locale, timeZone, hourCycle });
        say(m.my_work_plan_added({ title, time }));
      }
    } finally {
      begun.delete(id);
    }
  }

  async function focusOn({ id, title }: RoutineView, { onFocus }: RoutineLoop): Promise<void> {
    if (await onFocus({ id, title })) say(m.my_work_focus_started({ title }));
  }

  async function unarchive(routineId: string): Promise<void> {
    try {
      await store.patch(routineId, { archived: false });
    } catch (error) {
      workspace.report('save', error);
    }
  }
</script>

<div class="screen routine-hues" data-testid="routines-page">
  <DelayedPoliteNotice
    since={waits.values().next().value}
    message={m.today_plan_updating()}
    testId="routine-plan-wait"
  />
  <div class="inner" bind:clientWidth={width}>
    <header class="head">
      <div>
        <h1>{m.routine_title()}</h1>
        <p>{m.routine_subtitle()}</p>
      </div>
      <div class="actions">
        {#if list && logged(list)}
          <Button
            variant="outline"
            class="roomy:min-h-touch"
            data-testid="routine-export-csv"
            onclick={() => {
              saveRoutineCsv(list);
            }}
          >
            <FileDownIcon class="size-4" aria-hidden="true" />
            {m.routine_export_csv()}
          </Button>
        {/if}
        <Button
          class="roomy:min-h-touch"
          disabled={!list}
          data-testid="routine-new"
          onclick={(event: MouseEvent) => {
            edit(undefined, event.currentTarget as HTMLElement);
          }}
        >
          <PlusIcon class="size-4" aria-hidden="true" />
          {m.routine_new()}
        </Button>
      </div>
    </header>

    {#if store.writeFailed}
      <p class="notice" role="alert" data-testid="routine-write-failed">
        {m.routine_write_failed()}
      </p>
    {/if}

    {#if store.status === 'failed' && !list}
      <div class="empty" role="alert">
        <p>{m.routine_failed()}</p>
        <Button variant="outline" onclick={() => void store.load()}>{m.routine_retry()}</Button>
      </div>
    {:else if !list}
      <div
        class={['cards', threeColumns && 'three', twoColumns && 'two']}
        role="status"
        data-testid="routines-skeleton"
      >
        <span class="sr-only">{m.app_loading()}</span>
        {#each threeColumns ? [0, 1, 2] : [0, 1] as slot (slot)}
          <div
            class="grid animate-pulse grid-cols-1 gap-3 rounded-xl border p-4"
            aria-hidden="true"
          >
            <div class="h-5 w-40 rounded bg-muted"></div>
            <div class="h-9 w-full rounded-md bg-muted"></div>
            <div class="h-12 w-full rounded-md bg-muted/60"></div>
          </div>
        {/each}
      </div>
    {:else}
      <div class={['layout', docked && 'docked']}>
        <div class="main">
          {#if active.length === 0}
            <div class="empty" data-testid="routines-empty">
              <h2>{m.routine_empty_title()}</h2>
              <p>{m.routine_empty_body()}</p>
            </div>
          {:else}
            <div class={['cards', threeColumns && 'three', twoColumns && 'two']}>
              {#each active as routine (routine.id)}
                <RoutineCard
                  {store}
                  {routine}
                  today={list.today}
                  {locale}
                  timeZone={workspace.regional.timeZone}
                  loop={loop && {
                    planned: loop.isPlannedToday(routine.id),
                    planning: waits.has(routine.id),
                    onPlan: () => void planToday(routine, loop),
                    onFocus: () => void focusOn(routine, loop),
                  }}
                  onEdit={edit}
                  onPickDay={(
                    picked: RoutineView,
                    date: string,
                    from?: HTMLElement | SVGElement,
                  ) => {
                    day = { routineId: picked.id, date };
                    dayOpener = from;
                    dayOpen = true;
                  }}
                />
              {/each}
            </div>
          {/if}
          {#if archived.length > 0}
            <section class="archived" aria-labelledby="routines-archived">
              <h2 id="routines-archived">{m.routine_archived_heading()}</h2>
              <ul>
                {#each archived as routine (routine.id)}
                  <li data-hue={routine.color} data-testid="routine-archived">
                    <span class="title">{routine.icon} {routine.title}</span>
                    {#if routine.canEdit}
                      <Button
                        variant="outline"
                        size="sm"
                        class="roomy:min-h-touch"
                        data-testid="routine-unarchive"
                        onclick={() => void unarchive(routine.id)}
                      >
                        {m.routine_unarchive()}
                      </Button>
                    {/if}
                  </li>
                {/each}
              </ul>
            </section>
          {/if}
        </div>
        {#if teamed}
          <aside class="team">
            <RoutineTeamPanel {workspace} {store} routines={active} today={list.today} {locale} />
          </aside>
        {/if}
      </div>
    {/if}
  </div>
  <!-- There before anything is said, for it to be read out, and no taller than what is. -->
  <div role="status" class="status" data-testid="routine-said">
    {#if said}<p>{said}</p>{/if}
  </div>
</div>

<RoutineEditor bind:open={editing} {store} routine={edited} returnFocus={() => opener} />
{#if day}
  <RoutineDayEditor
    bind:open={dayOpen}
    {store}
    routine={dayRoutine}
    date={day.date}
    {locale}
    returnFocus={() => dayOpener}
  />
{/if}

<style>
  .screen {
    height: 100%;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 1rem 1rem calc(1rem + var(--safe-bottom) + var(--keyboard));
  }

  .inner {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    max-width: 112rem;
    gap: 1.25rem;
    margin-inline: auto;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 0.75rem;
    padding-bottom: 0.75rem;
    border-bottom: 1px solid var(--border);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  h1 {
    font-size: 1.375rem;
    font-weight: 600;
  }

  .head p,
  .empty p {
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }

  .notice {
    padding: 0.5rem 0.75rem;
    border: 1px solid var(--border);
    border-radius: 0.5rem;
    background: var(--muted);
    font-size: 0.875rem;
  }

  .status {
    position: sticky;
    bottom: 0.5rem;
    z-index: 10;
    display: grid;
    justify-items: center;
  }

  .status p {
    padding: 0.25rem 0.625rem;
    border-radius: 0.375rem;
    background: var(--foreground);
    color: var(--background);
    font-size: 0.8125rem;
  }

  .empty {
    display: grid;
    justify-items: center;
    gap: 0.5rem;
    padding: 3rem 1rem;
    border: 1px dashed var(--border);
    border-radius: 0.75rem;
    text-align: center;
  }

  .empty h2 {
    font-size: 1.0625rem;
    font-weight: 500;
  }

  .layout,
  .main,
  .cards {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
    align-items: start;
    gap: 1rem;
  }

  .archived {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
  }

  .archived h2 {
    color: var(--muted-foreground);
    font-size: 0.875rem;
    font-weight: 500;
  }

  .archived li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.5rem 0.75rem;
    border: 1px solid var(--border);
    border-radius: 0.5rem;
  }

  .archived .title {
    overflow: hidden;
    min-width: 0;
    color: var(--muted-foreground);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .layout.docked {
    grid-template-columns: minmax(0, 1fr) 20rem;
  }

  .docked .team {
    position: sticky;
    top: 0;
  }

  .cards.two {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .cards.three {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }

  @media (max-width: 26.25rem) {
    .screen {
      padding-inline: 0.5rem;
    }
  }
</style>
