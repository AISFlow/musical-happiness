<!--
  The reader's work in the workspace of the address, loaded on demand: the
  screen is the feature's (features/my-work/MyWorkScreen.svelte), anew for each
  workspace and each reader; where a card opens is the address's.

  The reader's plan of today and their focus timer are the hub's (features/today),
  which the screen may not import: they are put together with it here, for the
  reader signed in and while the space is open to them. The plan keeps a card's
  identifier and no title, and the timer names nothing of a space that is locked.
-->
<script lang="ts">
  import { loadModule } from '$lib/chunk-reload.svelte.ts';
  import type { PlannedCard } from '$lib/features/my-work/my-work-actions-of.ts';
  import { isStill, visitOf } from '$lib/features/my-work/my-work-visit.ts';
  import MyWorkScreen from '$lib/features/my-work/MyWorkScreen.svelte';
  import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
  import type { WorkItem } from '$lib/logic/my-work.ts';
  import { wallClockTime } from '$lib/logic/time.ts';
  import { minuteOfDay } from '$lib/logic/today-plan-items.ts';
  import { blockKey, freeStart, placeBlock } from '$lib/logic/today-time-blocks.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import { isGuest } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { goToPlace, routeOfPlace, type Place } from './places.ts';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    workspaceId: string;
  }

  let { workspace, router, workspaceId }: Props = $props();

  /** How long a card is planned for, as the hub plans one. */
  const CARD_MIN = 30;

  const placeOf = (boardId: string, cardId: string): Place => ({
    kind: 'card',
    id: cardId,
    containerId: boardId,
    workspaceId,
  });

  const today = new DeviceToday(() => workspace.regional.timeZone);
  const reader = $derived.by(() => {
    const visit = visitOf(workspace);
    return visit?.workspaceId === workspaceId ? visit.account : undefined;
  });
  // The hub lists a guest no cards, and would have no name for one in their plan.
  const planner = $derived(isGuest(workspace) ? undefined : reader);
  const plan = $derived(
    planner ? new DayPlan({ userId: planner, workspaceId, date: today.date }) : undefined,
  );
  $effect(() => plan?.follow());
  const planned = $derived(new Set(plan?.blocks.map(blockKey)));
  const keyOf = (cardId: string): string => blockKey({ kind: 'card', refId: cardId });

  function planCard(cardId: string): PlannedCard | undefined {
    if (!plan) return undefined;
    const { timeZone } = workspace.regional;
    const startMin = freeStart(plan.blocks, CARD_MIN, minuteOfDay(Date.now(), timeZone));
    if (startMin === undefined) return undefined;
    const block = { kind: 'card', refId: cardId, startMin, durationMin: CARD_MIN } as const;
    plan.change((blocks) => placeBlock(blocks, block));
    // A day that is full takes no more, however much of it is free.
    if (!planned.has(keyOf(cardId))) return undefined;
    const [hour, minute] = [Math.floor(startMin / 60), startMin % 60];
    return { at: wallClockTime(plan.place.date, hour, minute, timeZone), kept: plan.kept };
  }

  async function focusCard({ card, on }: WorkItem): Promise<boolean> {
    const visit = visitOf(workspace);
    const module = await loadModule(
      () => import('$lib/features/today/focus-session.svelte.ts'),
      (error) => {
        workspace.report('load', error);
      },
    );
    if (!isStill(workspace, visit)) return false;
    const session = module?.focusSession(workspace);
    if (!session) return false;
    const { workspaceId } = visit;
    const target = { kind: 'card', workspaceId, containerId: on.board.id, refId: card.id } as const;
    // Attaching reads the timer this browser keeps, which the focus then writes over: the page
    // may use it before its bar has. What the time log refuses the timer says itself.
    const detach = session.attach();
    void session.focusOn(target, card.title).finally(detach);
    return true;
  }
</script>

{#key `${workspaceId} ${workspace.me?.id ?? ''}`}
  <MyWorkScreen
    {workspace}
    {workspaceId}
    hrefOf={(boardId: string, cardId: string) =>
      router.href(routeOfPlace(router, placeOf(boardId, cardId)))}
    onOpenCard={(boardId: string, cardId: string) => {
      goToPlace(router, placeOf(boardId, cardId));
    }}
    isPlannedToday={(cardId: string) => planned.has(keyOf(cardId))}
    onPlanToday={plan && planCard}
    onFocusCard={reader ? focusCard : undefined}
  />
{/key}
