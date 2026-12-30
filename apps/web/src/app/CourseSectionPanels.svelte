<!--
  The tabs of a course past its units: the schedule, the meetings and the exams,
  each fetched as it is first opened. `CoursePage.svelte` shows them, never a
  public share link.
-->
<script lang="ts">
  import {
    courseExamsTabChunk,
    courseMeetingsTabChunk,
    courseScheduleTabChunk,
  } from '$lib/features/course/course-chunks.ts';
  import type { CourseStore } from '$lib/state/course.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { CourseTab } from './course-route.ts';
  import LazyView from './LazyView.svelte';
  import TimeTargetControl from './TimeTargetControl.svelte';

  interface Props {
    workspace: Workspace;
    store: CourseStore;
    tab: Exclude<CourseTab, 'units'>;
    focusMeetingId: string | undefined;
    unitHref: (unitId: string) => string;
    onOpenUnit: (unitId: string) => void;
    onBulkAdd: () => void;
  }

  let { workspace, store, tab, focusMeetingId, unitHref, onOpenUnit, onBulkAdd }: Props = $props();

  const timed = $derived(
    !store.course?.isTemplate && workspace.backend.time !== undefined && workspace.me !== undefined,
  );
</script>

{#snippet timer(unitId: string)}
  <TimeTargetControl
    {workspace}
    workspaceId={store.course?.workspaceId}
    containerId={store.courseId}
    blockId={unitId}
    defaultKind="lecture"
  />
{/snippet}

{#if tab === 'schedule'}
  <LazyView chunk={courseScheduleTabChunk}>
    {#snippet children(CourseScheduleTab)}
      <!-- What was picked and said there is of one course: another begins with none of it. -->
      {#key store.courseId}
        <CourseScheduleTab
          course={store}
          {unitHref}
          {onOpenUnit}
          {onBulkAdd}
          timer={timed ? timer : undefined}
        />
      {/key}
    {/snippet}
  </LazyView>
{:else if tab === 'meetings'}
  <LazyView chunk={courseMeetingsTabChunk}>
    {#snippet children(CourseMeetingsTab)}
      <CourseMeetingsTab course={store} {focusMeetingId} {onOpenUnit} />
    {/snippet}
  </LazyView>
{:else}
  <LazyView chunk={courseExamsTabChunk}>
    {#snippet children(CourseExamsTab)}
      <CourseExamsTab course={store} />
    {/snippet}
  </LazyView>
{/if}
