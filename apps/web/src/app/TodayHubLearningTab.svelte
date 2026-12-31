<!--
  Embedded "Today's learning" tab panel inside `TodayHubPage.svelte`: connects
  `LearningTodayView` to `LearningTodayStore` for the active workspace without
  registering a competing `nameWindow`. A unit completed or moved here is told to
  the hub (`onChanged`), whose tab badges count it. The lectures of today go into
  the reader's plan of the day from here (`lecture-planner.ts`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import LearningTodayView from '$lib/features/course/LearningTodayView.svelte';
  import type { LearningTodayItem } from '$lib/state/course-types.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';
  import { onScheduleDay, scheduleTimeZone } from '$lib/state/schedule-day.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { lecturePlanner } from './lecture-planner.ts';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    router: Router;
    /** Something due was completed here, or given another day. */
    onChanged?: (() => void) | undefined;
  }

  let { workspace, workspaceId, router, onChanged }: Props = $props();

  const store = $derived(new LearningTodayStore(workspace));
  const day = new DeviceToday(() => workspace.regional.timeZone);
  const planner = $derived(lecturePlanner(workspace, router, { workspaceId, date: day.date }));

  $effect(() => {
    const current = store;
    return () => {
      current.close();
    };
  });

  $effect(() => {
    const id = workspaceId;
    const current = store;
    untrack(() => {
      void current.load(id);
    });
  });

  // Past midnight, or in another time zone, today is another day than the list was read on.
  onScheduleDay(
    () => workspace,
    () => void store.refresh(workspaceId),
  );

  function unitHref(item: LearningTodayItem): string {
    return router.href({ workspaceId, courseId: item.courseId, unitId: item.unitId });
  }

  const scheduleOf = (courseId: string) =>
    ({ workspaceId, courseId, courseTab: 'schedule' }) as const;

  function openUnit(item: LearningTodayItem): void {
    router.go({ workspaceId, courseId: item.courseId, unitId: item.unitId });
  }
</script>

<LearningTodayView
  {store}
  {workspaceId}
  timeZone={scheduleTimeZone(workspace)}
  {unitHref}
  onOpenUnit={openUnit}
  courseScheduleHref={(courseId: string) => router.href(scheduleOf(courseId))}
  onOpenCourseSchedule={(courseId: string) => {
    router.go(scheduleOf(courseId));
  }}
  onRefresh={() => void store.load(workspaceId)}
  {onChanged}
  {planner}
  embedded
/>
