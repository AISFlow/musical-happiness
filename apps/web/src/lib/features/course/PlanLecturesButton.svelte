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
  }

  let { lectures, pace, planner }: Props = $props();

  let told = $state.raw<LecturesPlanned>();

  function textOf({ added, left, kept }: LecturesPlanned): string {
    return [
      added > 0 && m.course_today_plan_added({ count: added }),
      left > 0 && m.course_today_plan_left({ count: left }),
      added === 0 && left === 0 && m.course_today_plan_already(),
      !kept && m.today_plan_not_kept(),
    ]
      .filter((text) => text !== false)
      .join(' ');
  }

  function add(): void {
    told = planner.add(
      lectures.map((unit) => ({
        unitId: unit.unitId,
        minutes: studyLoad([unit], pace).minutes,
      })),
    );
  }
</script>

<div class="flex flex-wrap items-center gap-2" data-print-hide>
  <Button
    variant="outline"
    size="sm"
    class="gap-1.5 roomy:min-h-touch"
    data-testid="plan-today-lectures"
    onclick={add}
  >
    <CalendarPlusIcon class="size-3.5" aria-hidden="true" />
    {m.course_today_plan_add()}
  </Button>
  <span class="text-xs text-muted-foreground" role="status" data-testid="plan-today-told">
    {told ? textOf(told) : ''}
  </span>
  {#if told}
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
