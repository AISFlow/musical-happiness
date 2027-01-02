<!--
  Dialogs owned by an open diary (`DiaryPage`): the versions of the open entry, the
  entries in the trash, the import from Day One, and the diary's name and its deletion.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const dayOneImportChunk = new LazyChunk(
    () => import('$lib/features/diary/ImportDayOneDialog.svelte'),
  );
</script>

<script lang="ts">
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { bodyVersionsChunk } from '$lib/features/card/body-versions-chunk.ts';
  import type { VersionsReading } from '$lib/features/card/body-versions.svelte.ts';
  import DiaryNameDialog from '$lib/features/diary/DiaryNameDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { forTrashDays } from '$lib/logic/trash-days.ts';
  import type { DiaryStore } from '$lib/state/diary.svelte.ts';
  import { whileHere } from '$lib/state/here.ts';
  import type { Trash } from '$lib/state/trash.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import DiaryTrash from './DiaryTrash.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    diary: DiaryStore;
    /** What the diary is called, also without a name. */
    title: string;
    versionsReading: VersionsReading | undefined;
    versionsOpen: boolean;
    trash: Trash | undefined;
    trashOpen: boolean;
    importingDayOne: boolean;
    renaming: boolean;
    deleting: boolean;
  }

  let {
    workspace,
    router,
    diary,
    title,
    versionsReading,
    versionsOpen = $bindable(),
    trash,
    trashOpen = $bindable(),
    importingDayOne = $bindable(),
    renaming = $bindable(),
    deleting = $bindable(),
  }: Props = $props();

  async function rename(store: DiaryStore, name: string): Promise<void> {
    try {
      workspace.receiveContainer(
        await workspace.backend.patchContainer(store.diaryId, { title: name }),
      );
    } catch (error) {
      workspace.report('save', error);
    }
  }

  /** Deletes the diary; the page goes on to the first board, wiki or diary of the sidebar. */
  async function deleteDiary(store: DiaryStore): Promise<void> {
    const done = await whileHere(workspace, async () => {
      await workspace.deleteContainer(store.diaryId);
      return true;
    });
    if (!done || workspace.containers.some((left) => left.id === store.diaryId)) return;
    if (router.route.kind !== 'diary' || router.route.diaryId !== store.diaryId) return;
    const next = workspace.sidebar.flatMap((entry) => entry.containers)[0];
    if (next) router.openContainer(next);
    else router.go({ workspaceId: workspace.info?.id }, { replace: true });
  }
</script>

<!-- Another day or entry shown, the dialog of the one before goes with it. -->
{#if versionsReading}
  {@const reading = versionsReading}
  <LazyDialog chunk={bodyVersionsChunk} bind:open={versionsOpen}>
    {#snippet children(BodyVersions)}
      <BodyVersions
        bind:open={versionsOpen}
        {reading}
        container={{ workspace, canEdit: true }}
        of="entry"
      />
    {/snippet}
  </LazyDialog>
{/if}
<DiaryTrash bind:open={trashOpen} {trash} {workspace} />
<LazyDialog chunk={dayOneImportChunk} bind:open={importingDayOne}>
  {#snippet children(ImportDayOneDialog)}
    <ImportDayOneDialog bind:open={importingDayOne} {diary} />
  {/snippet}
</LazyDialog>
<DiaryNameDialog
  bind:open={renaming}
  initial={diary.diary?.title ?? ''}
  onSubmit={(name: string) => void rename(diary, name)}
/>
<ConfirmDialog
  bind:open={deleting}
  title={m.shell_delete_diary_title()}
  description={forTrashDays(
    workspace.trashRetentionDays,
    m.shell_delete_diary_info_one,
    m.shell_delete_diary_info,
    { title },
    m.shell_delete_diary_info_indefinite,
  )}
  confirmLabel={m['DeleteBoardDialog.confirm-delete']()}
  destructive
  onConfirm={() => void deleteDiary(diary)}
/>
