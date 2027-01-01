/**
 * The reader's plan of today for the lectures of a course (`features/course`), which may not
 * reach the hub's (`features/today`): they are put together here. A lecture is planned for as
 * long as the hub would plan it, and named by its identifier alone.
 */
import type { LecturePlanner, PlannedLecture } from '$lib/features/course/lecture-plan.ts';
import { DayPlan } from '$lib/features/today/day-plan.svelte.ts';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { minuteOfDay, planItems } from '$lib/logic/today-plan-items.ts';
import { blockKey, freeStart, placeBlock } from '$lib/logic/today-time-blocks.ts';
import { isGuest } from '$lib/state/people.ts';
import { isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { Router } from './router.svelte.ts';

/**
 * The plan of `date` in the workspace; none while it is not open to a reader signed in. None for
 * a guest either: the hub lists them no lectures, and would have no name for one in their plan.
 */
export function lecturePlanner(
  workspace: Workspace,
  router: Router,
  { workspaceId, date }: { workspaceId: string; date: CalendarDate },
): LecturePlanner | undefined {
  const { info, me } = workspace;
  if (!me || info?.id !== workspaceId || !isOpen(info) || isGuest(workspace)) return undefined;
  const { timeZone } = workspace.regional;
  const place = { userId: me.id, workspaceId, date };
  // Named: another tab may have gone to another workspace since, and a new one begins where it is.
  const hub = { todayHub: true, workspaceId };

  const itemsOf = (lectures: readonly PlannedLecture[]) => {
    const units = lectures.map(({ unitId, minutes }) => ({
      ...{ unitId, amount: minutes, amountUnit: 'minutes' as const },
      ...{ title: '', courseId: '', courseTitle: '', workspace: { workspaceId } },
    }));
    const source = { cards: [], units, reviews: [], meetings: [] };
    return planItems(source, [], { workspaceId, today: date, timeZone });
  };

  return {
    date,
    href: router.href(hub),
    onOpen: () => {
      router.go(hub);
    },
    add: async (lectures) => {
      const from = minuteOfDay(Date.now(), timeZone);
      // The hub reads what the browser keeps: so does each press, one after a refusal too.
      const plan = new DayPlan(place);
      let told = { added: 0, already: 0, left: 0 };
      // In one change: what another tab has put in by now is among `blocks`, and stays. It is
      // made anew where that tab puts in more meanwhile, and told of from the start then.
      const came = await plan.changeInTurn((blocks) => {
        told = { added: 0, already: 0, left: 0 };
        let there = blocks;
        for (const { key, kind, refId, durationMin } of itemsOf(lectures)) {
          if (there.some((block) => blockKey(block) === key)) {
            told.already += 1;
            continue;
          }
          const startMin = freeStart(there, durationMin, from);
          const next =
            startMin === undefined
              ? there
              : placeBlock(there, { kind, refId, startMin, durationMin });
          told[next === there ? 'left' : 'added'] += 1;
          there = next;
        }
        return there;
      });
      if (came === 'refused') return { added: 0, already: 0, left: 0, kept: false };
      return { ...told, kept: true };
    },
  };
}
