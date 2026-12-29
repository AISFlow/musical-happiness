<!--
  The routines of the workspace in the address, loaded on demand: the screen
  is the feature's (features/routines/RoutinesScreen.svelte), anew for each
  workspace and each reader.

  The reader's plan of today and their focus timer are the hub's (features/today),
  which the screen may not import: they are put together with it here, for the
  reader signed in and while the space is open to them. The plan keeps a routine's
  identifier and no title, and the timer names nothing of a space that is locked.
-->
<script lang="ts">
  import { loadModule } from '$lib/chunk-reload.svelte.ts';
  import type { PlannedRoutine, RoutineLoop } from '$lib/features/routines/routine-loop.ts';
  import RoutinesScreen from '$lib/features/routines/RoutinesScreen.svelte';
  import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
  import { wallClockTime } from '$lib/logic/time.ts';
  import { minuteOfDay } from '$lib/logic/today-plan-items.ts';
  import { blockKey, freeStart, placeBlock } from '$lib/logic/today-time-blocks.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import { isOpen } from '$lib/state/workspace-entry.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace, workspaceId }: { workspace: Workspace; workspaceId: string } = $props();

  /** How long a routine is planned for, as the hub plans one. */
  const ROUTINE_MIN = 15;

  /** Who reads the space `id` now; nobody while it is another one's turn, or locked. */
  function readerOf(id: string): string | undefined {
    const { info, me } = workspace;
    return me && info?.id === id && isOpen(info) ? me.id : undefined;
  }

  const today = new DeviceToday(() => workspace.regional.timeZone);
  const reader = $derived(readerOf(workspaceId));
  const plan = $derived(
    reader ? new DayPlan({ userId: reader, workspaceId, date: today.date }) : undefined,
  );
  $effect(() => plan?.follow());
  const planned = $derived(new Set(plan?.blocks.map(blockKey)));
  const keyOf = (routineId: string): string => blockKey({ kind: 'routine', refId: routineId });

  function planRoutine(routineId: string): PlannedRoutine | undefined {
    if (!plan) return undefined;
    const { timeZone } = workspace.regional;
    const startMin = freeStart(plan.blocks, ROUTINE_MIN, minuteOfDay(Date.now(), timeZone));
    if (startMin === undefined) return undefined;
    const block = {
      kind: 'routine',
      refId: routineId,
      startMin,
      durationMin: ROUTINE_MIN,
    } as const;
    plan.change((blocks) => placeBlock(blocks, block));
    // A day that is full takes no more, however much of it is free.
    if (!planned.has(keyOf(routineId))) return undefined;
    const [hour, minute] = [Math.floor(startMin / 60), startMin % 60];
    return { at: wallClockTime(plan.place.date, hour, minute, timeZone), kept: plan.kept };
  }

  async function focusRoutine({ id, title }: { id: string; title: string }): Promise<boolean> {
    const [at, by] = [workspaceId, reader];
    const module = await loadModule(
      () => import('$lib/features/today/focus-session.svelte.ts'),
      (error) => {
        workspace.report('load', error);
      },
    );
    // Asked for by a reader who has gone since, or in a space locked since, it is for nobody.
    if (!by || readerOf(at) !== by) return false;
    const session = module?.focusSession(workspace);
    if (!session) return false;
    // Attaching reads the timer this browser keeps, which the focus then writes over: the page
    // may use it before its bar has. What the time log refuses the timer says itself.
    const detach = session.attach();
    const target = { kind: 'routine', workspaceId: at, containerId: '', refId: id } as const;
    void session.focusOn(target, title).finally(detach);
    return true;
  }

  const loop: RoutineLoop = {
    isPlannedToday: (routineId) => planned.has(keyOf(routineId)),
    onPlanToday: planRoutine,
    onFocus: focusRoutine,
  };
</script>

{#key `${workspaceId} ${workspace.me?.id ?? ''}`}
  <RoutinesScreen {workspace} {workspaceId} loop={reader ? loop : undefined} />
{/key}
