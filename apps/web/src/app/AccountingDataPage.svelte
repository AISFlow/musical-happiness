<!--
  The accounting data workbench of the workspace in the address (`/w/{ws}/accounting-data`),
  fetched only when it is opened, and only where the workspace's organization has the
  module on (`WorkspacePane`): the screen is the feature's (AccountingWorkbench.svelte);
  where a stored extraction opens is the address's, and the academic studio the rows of a
  preview are handed to is opened here, on a body of its own that no editor writes into.
-->
<script lang="ts">
  import AcademicStudioHost from '$lib/features/academic/AcademicStudioHost.svelte';
  import { AcademicStudioOpener } from '$lib/features/academic/opener.svelte.ts';
  import { StudioState } from '$lib/features/academic/studio.svelte.ts';
  import AccountingWorkbench from '$lib/features/accounting-data/AccountingWorkbench.svelte';
  import type { AccountingData } from '$lib/state/accounting-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { ANY_VIEW } from './route-path.ts';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    workspaceId: string;
    load: () => Promise<AccountingData>;
  }

  let { workspace, router, workspaceId, load }: Props = $props();

  /** The boards of the workspace an extraction can be stored on. */
  const boards = $derived(
    workspace.containers.filter(
      (one) =>
        one.kind === 'board' &&
        one.workspaceId === workspaceId &&
        !one.isTemplate &&
        one.deletedAt === undefined,
    ),
  );

  const opener = new AcademicStudioOpener();

  function openStudio(csv: string, name: string): void {
    const state = new StudioState();
    if (!state.load(csv, name)) return;
    state.tab = 'table';
    const body = `accounting-data:${name}`;
    opener.kept = { body, state };
    opener.body = body;
    opener.editor = undefined;
    opener.open = true;
  }
</script>

{#key workspaceId}
  <AccountingWorkbench
    {workspaceId}
    {load}
    {boards}
    cardHref={(boardId: string, cardId: string) =>
      router.href({ workspaceId, boardId, viewId: ANY_VIEW, cardId })}
    {openStudio}
  />
{/key}

<AcademicStudioHost {opener} />
