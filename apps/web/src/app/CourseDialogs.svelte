<!--
  Dialogs owned by an open course screen: moving a unit, creating/renaming a
  chapter, confirming unit/chapter or course deletion, unit trash, sharing, and
  course settings.
-->
<script lang="ts">
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { bodyVersionsChunk } from '$lib/features/card/body-versions-chunk.ts';
  import type { VersionsReading } from '$lib/features/card/body-versions.svelte.ts';
  import ChapterNameDialog from '$lib/features/course/ChapterNameDialog.svelte';
  import { courseSettingsDialogChunk } from '$lib/features/course/course-chunks.ts';
  import { shareDialogChunk, trashDialogChunk } from '$lib/features/shell/dialog-chunks.ts';
  import { movePageDialogChunk } from '$lib/features/wiki/dialog-chunks.ts';
  import { COURSE_MOVE_LABELS } from '$lib/features/wiki/tree-actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PagePlace, TreeRules } from '$lib/logic/page-moves.ts';
  import { withDescendants } from '$lib/logic/page-tree.ts';
  import { forTrashDays } from '$lib/logic/trash-days.ts';
  import type { CourseUnit } from '$lib/state/course-types.ts';
  import type { CourseLooks, CourseStore } from '$lib/state/course.svelte.ts';
  import type { Trash } from '$lib/state/trash.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    store: CourseStore;
    router: Router;
    rules: TreeRules<CourseUnit>;
    moving: string | undefined;
    movingOpen: boolean;
    onMoveUnit: (id: string, to: PagePlace) => void;
    chapterDialog: { mode: 'create' } | { mode: 'rename'; chapter: CourseUnit };
    chapterOpen: boolean;
    onSubmitChapter: (title: string) => void;
    deleting: CourseUnit | undefined;
    deleteOpen: boolean;
    trash: Trash | undefined;
    trashOpen: boolean;
    sharing: boolean;
    settingsOpen: boolean;
    deleteCourseOpen: boolean;
    onDeleteCourse: () => void;
    versionsReading?: VersionsReading | undefined;
    versionsOpen?: boolean;
  }

  let {
    workspace,
    store,
    router,
    rules,
    moving,
    movingOpen = $bindable(),
    onMoveUnit,
    chapterDialog,
    chapterOpen = $bindable(),
    onSubmitChapter,
    deleting,
    deleteOpen = $bindable(),
    trash,
    trashOpen = $bindable(),
    sharing = $bindable(),
    settingsOpen = $bindable(),
    deleteCourseOpen = $bindable(),
    onDeleteCourse,
    versionsReading,
    versionsOpen = $bindable(false),
  }: Props = $props();

  const below = $derived(deleting ? withDescendants(store.units, deleting.id).size - 1 : 0);
  const isChapter = $derived(deleting?.kind === 'chapter');
  /** How long what is deleted stays in the trash, which the questions say. */
  const days = $derived(workspace.trashRetentionDays);
  const delTitle = $derived(
    deleting?.title || (isChapter ? m.course_chapter_untitled() : m.course_unit_untitled()),
  );

  const completedByUser = $derived.by<Record<string, number>>(() => {
    const counts: Record<string, number> = {};
    for (const member of store.progressSummary?.members ?? []) {
      counts[member.userId] = member.completedUnits;
    }
    return counts;
  });

  function memberProgress(userId: string): string | undefined {
    const summary = store.progressSummary;
    const raw = completedByUser[userId];
    if (!summary || raw === undefined) return undefined;
    const total = summary.totalUnits;
    const completed = Math.min(raw, total);
    const percent = total > 0 ? Math.round((completed / total) * 100) : 0;
    return m.course_progress_rate({ percent, completed, total });
  }
</script>

<LazyDialog chunk={movePageDialogChunk} bind:open={movingOpen}>
  {#snippet children(MovePageDialog)}
    <MovePageDialog
      bind:open={movingOpen}
      wiki={store}
      pageId={moving}
      {rules}
      labels={COURSE_MOVE_LABELS}
      onMove={onMoveUnit}
    />
  {/snippet}
</LazyDialog>

<ChapterNameDialog
  bind:open={chapterOpen}
  mode={chapterDialog.mode}
  initial={chapterDialog.mode === 'rename' ? chapterDialog.chapter.title : ''}
  onSubmit={onSubmitChapter}
/>

<ConfirmDialog
  bind:open={deleteOpen}
  title={isChapter ? m.course_delete_chapter_title() : m.course_delete_unit_title()}
  description={isChapter
    ? below > 0
      ? forTrashDays(
          days,
          m.course_delete_chapter_below_one,
          m.course_delete_chapter_below,
          { title: delTitle, count: below },
          m.course_delete_chapter_below_indefinite,
        )
      : forTrashDays(
          days,
          m.course_delete_chapter_alone_one,
          m.course_delete_chapter_alone,
          { title: delTitle },
          m.course_delete_chapter_alone_indefinite,
        )
    : forTrashDays(
        days,
        m.course_delete_unit_info_one,
        m.course_delete_unit_info,
        { title: delTitle },
        m.course_delete_unit_info_indefinite,
      )}
  confirmLabel={m.shared_delete()}
  destructive
  onConfirm={() => {
    if (deleting) void store.deleteUnit(deleting.id);
  }}
  focusAfter={() =>
    document.querySelector<HTMLElement>(
      '[data-testid="unit-tree"] [role="treeitem"][tabindex="0"]',
    )}
/>

{#if store.canEdit}
  <LazyDialog chunk={trashDialogChunk} bind:open={trashOpen}>
    {#snippet children(TrashDialog)}
      <TrashDialog
        bind:open={trashOpen}
        {trash}
        {workspace}
        title={m.course_trash()}
        description={days === null
          ? m.course_trash_retention_indefinite()
          : m.course_trash_retention({ days })}
        untitled={m.course_unit_untitled()}
        belowLabel={(count: number) => m.course_trash_below({ count })}
        testId="unit-trash"
      />
    {/snippet}
  </LazyDialog>
{/if}

{#if store.course}
  {@const shownCourse = store.course}
  <LazyDialog chunk={shareDialogChunk} bind:open={sharing}>
    {#snippet children(ShareDialog)}
      <ShareDialog
        bind:open={sharing}
        {workspace}
        shareable={store}
        membersOnly={!store.canShare}
        readOnly={!store.shownPermissions.canManageRoles}
        canManageVisibility={store.shownPermissions.canManageVisibility}
        {memberProgress}
        linkOf={(readToken: string) =>
          new URL(router.href({ boardId: store.courseId, readToken }), location.href).href}
      />
    {/snippet}
  </LazyDialog>
  <LazyDialog chunk={courseSettingsDialogChunk} bind:open={settingsOpen}>
    {#snippet children(CourseSettingsDialog)}
      <CourseSettingsDialog
        bind:open={settingsOpen}
        course={shownCourse}
        onSave={(looks: CourseLooks) => void store.changeCourse(looks)}
      />
    {/snippet}
  </LazyDialog>
{/if}

<ConfirmDialog
  bind:open={deleteCourseOpen}
  title={m.shell_delete_course_title()}
  description={forTrashDays(
    days,
    m.shell_delete_course_info_one,
    m.shell_delete_course_info,
    { title: store.course?.title || m.course_untitled() },
    m.shell_delete_course_info_indefinite,
  )}
  confirmLabel={m['DeleteBoardDialog.confirm-delete']()}
  destructive
  onConfirm={onDeleteCourse}
/>

{#if versionsReading}
  {@const reading = versionsReading}
  <LazyDialog chunk={bodyVersionsChunk} bind:open={versionsOpen}>
    {#snippet children(BodyVersions)}
      <BodyVersions bind:open={versionsOpen} {reading} container={store} of="unit" />
    {/snippet}
  </LazyDialog>
{/if}
