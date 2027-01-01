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
  import type { RoutineLoop } from '$lib/features/routines/routine-loop.ts';
  import RoutinesScreen from '$lib/features/routines/RoutinesScreen.svelte';
  import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
  import { blockKey } from '$lib/logic/today-time-blocks.ts';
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

  const loop = $derived<RoutineLoop | undefined>(
    plan && {
      isPlannedToday: (routineId: string) => planned.has(keyOf(routineId)),
      onPlanToday: (routineId: string) =>
        plan.planNext(
          { kind: 'routine', refId: routineId, durationMin: ROUTINE_MIN },
          workspace.regional.timeZone,
        ),
      onFocus: focusRoutine,
    },
  );
</script>

{#key `${workspaceId} ${workspace.me?.id ?? ''}`}
  <RoutinesScreen {workspace} {workspaceId} {loop} />
{/key}
