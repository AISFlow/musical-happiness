<!--
  The accounting data workbench of the workspace in the address (`/w/{ws}/accounting-data`),
  fetched only when it is opened, and only where the workspace's organization has the
  module on (`WorkspacePane`): the screen is the feature's (AccountingWorkbench.svelte);
  where a stored extraction opens is the address's, and the academic studio the rows of a
  preview are handed to is opened here, on a fresh state per opening that closes whenever
  the workspace changes.
-->
<script lang="ts">
  import AcademicStudioHost from '$lib/features/academic/AcademicStudioHost.svelte';
  import type { DelimitedProblem } from '$lib/features/academic/data/delimited.ts';
  import { AcademicStudioOpener } from '$lib/features/academic/opener.svelte.ts';
  import { StudioState } from '$lib/features/academic/studio.svelte.ts';
  import AccountingWorkbench from '$lib/features/accounting-data/AccountingWorkbench.svelte';
  import { ACCOUNTING_ROUTE_SLUG } from '$lib/features/accounting-data/spec.ts';
  import type { AccountingData } from '$lib/state/accounting-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import NotFound from './NotFound.svelte';
  import { ANY_VIEW } from './route-path.ts';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    workspaceId: string;
    slug: string;
    load: () => Promise<AccountingData>;
  }

  let { workspace, router, workspaceId, slug, load }: Props = $props();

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
  let studioOpens = 0;

  $effect(() => {
    // Track workspaceId so switching workspaces closes any open studio and clears its state.
    if (!workspaceId) return;
    return () => {
      opener.open = false;
      opener.kept = undefined;
      opener.body = undefined;
      opener.editor = undefined;
    };
  });

  function openStudio(csv: string, name: string): DelimitedProblem | undefined {
    const state = new StudioState();
    if (!state.load(csv, name)) return state.loadProblem ?? 'empty';
    state.tab = 'table';
    studioOpens += 1;
    const body = `accounting-data:${String(studioOpens)}:${name}`;
    opener.kept = { body, state };
    opener.body = body;
    opener.editor = undefined;
    opener.open = true;
    return undefined;
  }

  function openCard(boardId: string, cardId: string): void {
    router.go({ workspaceId, boardId, viewId: ANY_VIEW, cardId });
  }
</script>

{#if slug !== ACCOUNTING_ROUTE_SLUG}
  <NotFound {router} />
{:else}
  {#key workspaceId}
    <AccountingWorkbench
      {workspaceId}
      {load}
      {boards}
      cardHref={(boardId: string, cardId: string) =>
        router.href({ workspaceId, boardId, viewId: ANY_VIEW, cardId })}
      onOpenCard={openCard}
      {openStudio}
      onGone={() => void workspace.reloadWorkspaces()}
    />
    <AcademicStudioHost {opener} />
  {/key}
{/if}
