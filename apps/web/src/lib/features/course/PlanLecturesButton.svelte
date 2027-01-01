<!--
  Puts the lectures of today that are still to do in the reader's plan of the day,
  each for as long as it takes at their pace, and tells what came of it with the
  way to the plan. Pressed again it adds nothing twice, and moves nothing.
-->
<script lang="ts">
  import CalendarPlusIcon from '@lucide/svelte/icons/calendar-plus';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { studyLoad, type LecturePace, type StudyUnit } from '$lib/logic/lecture-pacing.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { LecturePlanner, LecturesPlanned } from './lecture-plan.ts';
  import { openLink } from './open-link.ts';

  interface Props {
    lectures: readonly Pick<StudyUnit, 'unitId' | 'amount' | 'amountUnit'>[];
    pace: LecturePace;
    planner: LecturePlanner;
    /** The day of one of them is being changed, or whether it is done: they may not be today's. */
    busy: boolean;
  }

  let { lectures, pace, planner, busy }: Props = $props();

  const which = $derived(lectures.map((unit) => unit.unitId).join());
  const nothingOf = (_which: string): LecturesPlanned | undefined => undefined;
  /** Of the lectures there were as it was pressed: nothing is said of others. */
  let told = $derived(nothingOf(which));
  /** Pressed, and waiting for its turn: another tab may be at the plan. */
  let planning = $state(false);

  function textOf({ added, left, kept }: LecturesPlanned): string {
    if (!kept) return m.course_today_plan_not_saved();
    return [
      added > 0 && m.course_today_plan_added({ count: added }),
      left > 0 && m.course_today_plan_left({ count: left }),
      added === 0 && left === 0 && m.course_today_plan_already(),
    ]
      .filter((text) => text !== false)
      .join(' ');
  }

  async function add(): Promise<void> {
    if (planning) return;
    const asked = new Set(lectures.map(({ unitId }) => unitId));
    // Taken away first: the same words said again are heard again.
    [told, planning] = [undefined, true];
    try {
      // Those asked for that are still shown as the turn comes: one finished or moved by then is
      // no longer to do today, and one that has come since was not asked for.
      const came = await planner.add(() =>
        lectures
          .filter(({ unitId }) => asked.has(unitId))
          .map((unit) => ({ unitId: unit.unitId, minutes: studyLoad([unit], pace).minutes })),
      );
      if (lectures.every(({ unitId }) => asked.has(unitId))) told = came;
    } finally {
      planning = false;
    }
  }
</script>

<div class="flex flex-wrap items-center gap-2" data-print-hide>
  <Button
    variant="outline"
    size="sm"
    class="gap-1.5 roomy:min-h-touch"
    disabled={busy}
    aria-busy={planning}
    data-testid="plan-today-lectures"
    onclick={() => void add()}
  >
    <CalendarPlusIcon class="size-3.5" aria-hidden="true" />
    {m.course_today_plan_add()}
  </Button>
  <span class="text-xs text-muted-foreground" role="status" data-testid="plan-today-told">
    {told ? textOf(told) : ''}
  </span>
  {#if told?.kept}
    <a
      href={planner.href}
      class="inline-flex items-center justify-center text-xs font-medium text-primary hover:underline roomy:min-h-touch roomy:min-w-touch"
      data-testid="plan-today-open"
      onclick={(event) => {
        openLink(event, planner.onOpen);
      }}
    >
      {m.course_today_plan_open()}
    </a>
  {/if}
</div>
