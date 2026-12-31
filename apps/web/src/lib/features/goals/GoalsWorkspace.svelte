<!--
  The goals of a workspace (`/w/{workspaceId}/goals`): the alignment tree with
  the period, status and pace pills above it, the goal selected with where it
  is headed and its key results, and its weekly check-ins (GoalCheckins.svelte).
  Three panes side by side on a wide screen (from 1440px), two on a laptop (from
  1024px: the check-ins under the goal), where the list and the goal scroll each
  for itself; and one over another below that, where the page scrolls, the goal
  replaces the list and the check-in is written in a sheet from the bottom on a
  compact page.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { page } from '$lib/layout/room.svelte.ts';
  import { paceCounts, paceOf, type PaceState, type ReaderDay } from '$lib/logic/goal-forecast.ts';
  import { alignmentOrder, statusCounts } from '$lib/logic/goal-view.ts';
  import type {
    CheckinStatus,
    CreateGoalRequest,
    CreateKeyResultRequest,
    KeyResultView,
  } from '$lib/state/goal-types.ts';
  import { GoalsStore } from '$lib/state/goals.svelte.ts';
  import { administers } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import GoalCard from './GoalCard.svelte';
  import GoalCheckins from './GoalCheckins.svelte';
  import GoalDetailPane from './GoalDetailPane.svelte';
  import GoalFormDialog from './GoalFormDialog.svelte';
  import GoalOutlook from './GoalOutlook.svelte';
  import GoalPaceStrip from './GoalPaceStrip.svelte';
  import GoalsToolbar from './GoalsToolbar.svelte';
  import KeyResultFormDialog from './KeyResultFormDialog.svelte';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    /** The goal the address names. */
    goalId: string | undefined;
    /** The reader's day, by which the goals keep pace; without it none is said. */
    day?: ReaderDay | undefined;
    goalHref: (goalId: string | undefined) => string;
    containerHref: (containerId: string) => string;
    onGoal: (goalId: string | undefined) => void;
    onOpenContainer: (containerId: string) => void;
  }

  let {
    workspace,
    workspaceId,
    goalId,
    day,
    goalHref,
    containerHref,
    onGoal,
    onOpenContainer,
  }: Props = $props();

  const store = untrack(() => new GoalsStore(workspace, workspaceId));
  $effect(() => {
    void store.load({});
    return () => {
      store.close();
    };
  });
  $effect(() => {
    const id = goalId;
    untrack(() => void store.select(id));
  });

  const goals = $derived(store.list?.goals ?? []);
  const allGoals = $derived(store.catalog.length > 0 ? store.catalog : goals);
  const paces = $derived(
    new Map(
      goals.flatMap((view) => {
        const pace = day && paceOf(view, day.today);
        return pace ? [[view.goal.id, pace] as const] : [];
      }),
    ),
  );
  let paceChosen = $state<PaceState>();
  const placed = $derived(
    alignmentOrder(
      paceChosen ? goals.filter(({ goal }) => paces.get(goal.id)?.state === paceChosen) : goals,
    ),
  );
  const counts = $derived(statusCounts(store.statusPool));
  const detail = $derived(store.detail?.view.goal.id === goalId ? store.detail : undefined);
  const shownId = $derived(detail?.view.goal.id);
  /** Of the goal opened; none for one that takes no check-ins. */
  const pace = $derived(detail && day && paceOf(detail.view, day.today));
  const canDeleteGoal = $derived(
    detail !== undefined &&
      (detail.view.goal.ownerUserId === workspace.me?.id ||
        detail.view.goal.createdBy === workspace.me?.id ||
        administers(workspace)),
  );
  const compact = $derived(page.stage === 'compact');
  const boards = $derived(
    workspace.containers
      .filter((one) => one.kind === 'board' && !one.isTemplate)
      .map((one) => ({ id: one.id, title: one.title })),
  );

  let goalFormOpen = $state(false);
  let goalFormMode = $state<'new' | 'edit'>('new');
  let krForm = $state(false);
  let sheet = $state(false);
  let checkins = $state<{ draft: (text: string) => boolean }>();
  let deleting = $state(false);
  /** The key result whose removal waits for a yes. */
  let removingKr = $state<KeyResultView>();
  let confirmKr = $state(false);

  const columns = new MediaQuery('min-width: 64rem');
  /** Where the list was left, whose place the goal takes on a narrow screen. */
  let listTop = 0;

  /** A goal is read from its start once it is shown, and the list on from where it was left. */
  const readFrom = (id: string | undefined) => (reading: HTMLElement) => {
    const box = untrack(() => columns.current) ? reading : reading.parentElement;
    if (box) box.scrollTop = id === undefined && box !== reading ? listTop : 0;
  };

  /** Side by side the page keeps no place of the list: once narrow, it is where the page stands then. */
  const narrowed = (goalsPage: HTMLElement) => {
    if (!columns.current) listTop = untrack(() => shownId) ? 0 : goalsPage.scrollTop;
  };

  /** Runs a write, telling the form whether it went through; the shell shows why not. */
  async function saved(write: () => Promise<unknown>): Promise<boolean> {
    try {
      return (await write()) !== undefined;
    } catch (error) {
      workspace.report('save', error);
      return false;
    }
  }

  function saveGoal(request: CreateGoalRequest): Promise<boolean> {
    if (goalFormMode === 'edit' && detail) {
      return saved(() => store.patch(detail.view.goal.id, request));
    }
    return saved(async () => {
      const made = await store.create(request);
      if (made) onGoal(made.goal.id);
      return made;
    });
  }

  function addKeyResult(request: CreateKeyResultRequest): Promise<boolean> {
    const id = detail?.view.goal.id;
    return id ? saved(() => store.addKeyResult(id, request)) : Promise.resolve(false);
  }

  function showAll(): void {
    paceChosen = undefined;
    if (store.query.status) void store.load({ ...store.query, status: undefined });
  }
</script>

<div
  class="goals"
  data-testid="goals-page"
  data-selected={detail ? 'true' : 'false'}
  data-compact={compact ? 'true' : 'false'}
  onscroll={({ currentTarget }) => {
    if (!shownId) listTop = currentTarget.scrollTop;
  }}
  {@attach narrowed}
>
  <header class="top">
    <GoalsToolbar
      periods={store.list?.periods ?? []}
      period={store.query.period}
      status={store.query.status === 'dropped' ? undefined : store.query.status}
      paced={paceChosen !== undefined}
      includeArchived={store.query.includeArchived === true}
      {counts}
      activeCount={store.list?.activeCount ?? 0}
      activeLimit={store.list?.activeLimit ?? 200}
      onPeriod={(period: string | undefined) => void store.load({ ...store.query, period })}
      onStatus={(status: CheckinStatus | undefined) => void store.load({ ...store.query, status })}
      onAll={showAll}
      onIncludeArchived={(includeArchived: boolean) =>
        void store.load({ ...store.query, includeArchived: includeArchived || undefined })}
      onSearch={(q: string) => void store.load({ ...store.query, q: q || undefined })}
      onNew={() => {
        goalFormMode = 'new';
        goalFormOpen = true;
      }}
    />
    <GoalPaceStrip
      counts={paceCounts(paces.values())}
      chosen={paceChosen}
      onPace={(chosen: PaceState | undefined) => (paceChosen = chosen)}
    />
  </header>

  <section class="list" aria-label={m.goals_list_label()} data-testid="goals-list">
    {#if store.status === 'loading' && !store.list}
      <div class="grid gap-2" role="status" data-testid="goals-skeleton">
        <span class="sr-only">{m.app_loading()}</span>
        {#each [0, 1, 2] as slot (slot)}
          <div class="grid animate-pulse gap-2 rounded-lg border p-3" aria-hidden="true">
            <div class="h-4 w-40 rounded bg-muted"></div>
            <div class="h-4 w-24 rounded bg-muted/60"></div>
          </div>
        {/each}
      </div>
    {:else if store.status === 'failed' && !store.list}
      <div class="failed-load" role="alert" data-testid="goals-load-error">
        <p class="muted">{m.app_problem_load()}</p>
        <Button
          variant="outline"
          size="sm"
          class="roomy:min-h-touch"
          onclick={() => void store.load(store.query, true)}
        >
          {m.app_retry()}
        </Button>
      </div>
    {:else if placed.length === 0}
      <p class="muted" data-testid="goals-empty">
        {store.query.q || store.query.status || store.query.period || paceChosen
          ? m.goals_empty_filtered()
          : m.goals_empty()}
      </p>
    {:else}
      <ul>
        {#each placed as { view, depth } (view.goal.id)}
          <li>
            <GoalCard
              {view}
              pace={paces.get(view.goal.id)}
              {depth}
              selected={view.goal.id === goalId}
              href={goalHref(view.goal.id)}
              onSelect={() => {
                onGoal(view.goal.id);
              }}
            />
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <div class="reading" {@attach readFrom(shownId)}>
    <section class="detail" data-testid="goals-detail-pane">
      {#if detail}
        <Button
          variant="ghost"
          class="back"
          onclick={() => {
            onGoal(undefined);
          }}
        >
          ← {m.goals_back()}
        </Button>
        <GoalDetailPane
          {detail}
          goals={allGoals}
          canDelete={canDeleteGoal}
          outlook={pace && outlook}
          goalHref={(id: string) => goalHref(id)}
          {containerHref}
          onGoal={(id: string) => {
            onGoal(id);
          }}
          {onOpenContainer}
          onEdit={() => {
            goalFormMode = 'edit';
            goalFormOpen = true;
          }}
          onArchive={(nextArchived: boolean) => {
            if (nextArchived) sheet = false;
            void saved(() => store.patch(detail.view.goal.id, { archived: nextArchived }));
          }}
          onDelete={() => (deleting = true)}
          onAddKeyResult={() => (krForm = true)}
          onValue={(kr: KeyResultView, value: number) =>
            void store.setValue(detail.view.goal.id, kr.id, value)}
          onRemoveKeyResult={(kr: KeyResultView) => {
            removingKr = kr;
            confirmKr = true;
          }}
        />
      {:else}
        <p class="muted pick">{m.goals_select_prompt()}</p>
      {/if}
      {#snippet outlook()}
        {#if detail && pace && day}
          <GoalOutlook
            {workspace}
            {detail}
            {pace}
            {day}
            onDraft={(draft: string) => checkins?.draft(draft) ?? false}
          />
        {/if}
      {/snippet}
    </section>

    {#if detail}
      <GoalCheckins
        bind:this={checkins}
        bind:sheet
        {workspace}
        {store}
        {detail}
        {compact}
        save={saved}
      />
    {/if}
  </div>
</div>

<GoalFormDialog
  bind:open={goalFormOpen}
  goal={goalFormMode === 'edit' ? detail?.view.goal : undefined}
  hasChildren={goalFormMode === 'edit' && (detail?.childGoalIds.length ?? 0) > 0}
  goals={allGoals}
  period={store.query.period}
  saving={store.saving}
  onSave={saveGoal}
/>

<KeyResultFormDialog bind:open={krForm} {boards} saving={store.saving} onSave={addKeyResult} />

{#if detail}
  <ConfirmDialog
    bind:open={deleting}
    title={m.goals_delete_confirm({ title: detail.view.goal.title })}
    confirmLabel={m.goals_delete()}
    destructive
    onConfirm={() => {
      const id = detail.view.goal.id;
      void saved(async () => {
        await store.remove(id);
        onGoal(undefined);
        return true;
      });
    }}
  />
  <ConfirmDialog
    bind:open={confirmKr}
    title={m.goals_kr_delete_confirm({ title: removingKr?.title ?? '' })}
    confirmLabel={m.goals_delete()}
    destructive
    onConfirm={() => {
      const kr = removingKr;
      if (kr) void saved(() => store.removeKeyResult(kr.goalId, kr.id));
    }}
  />
{/if}

<style>
  /* A load that failed: a line, and what to do about it under it. */
  .failed-load {
    display: grid;
    justify-items: start;
    gap: 0.5rem;
  }
  .goals {
    --end: calc(1rem + var(--safe-bottom) + var(--keyboard));

    display: grid;
    gap: 1rem;
    align-content: start;
    width: 100%;
    max-width: 112rem;
    margin-inline: auto;
    padding: 1rem 1rem var(--end);
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: 'top' 'list' 'reading';
  }
  .top {
    grid-area: top;
  }
  .list {
    grid-area: list;
  }
  .reading {
    display: grid;
    gap: inherit;
    grid-area: reading;
    align-content: start;
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: 'detail' 'checkins';
  }
  .detail {
    grid-area: detail;
    min-width: 0;
  }
  .list ul {
    display: grid;
    gap: 0.5rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .muted {
    margin: 0;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .goals :global(.back),
  .goals :global(.touch) {
    min-height: 2.75rem;
  }
  /* One over another: the goal takes the list's place, with a way back. */
  @media (max-width: 63.99rem) {
    .goals[data-selected='true'] .list,
    .goals[data-selected='false'] .reading {
      display: none;
    }
  }
  @media (min-width: 64rem) {
    .goals {
      grid-template-columns: minmax(17rem, 22rem) minmax(0, 1fr);
      grid-template-areas: 'top top' 'list reading';
      /* A window too low for both rows scrolls as a whole. */
      grid-template-rows: auto minmax(16rem, 1fr);
    }
    .detail :global(.back) {
      display: none;
    }
  }
  @media (min-width: 90rem) {
    .goals {
      grid-template-columns: minmax(18rem, 24rem) minmax(0, 1fr);
    }
    .reading {
      grid-template-columns: minmax(0, 1fr) minmax(20rem, 28rem);
      grid-template-areas: 'detail checkins';
    }
  }
  @media (min-width: 120rem) {
    .goals {
      grid-template-columns: minmax(20rem, 26rem) minmax(0, 1fr);
      gap: 1.25rem;
      padding: 1.25rem 1.5rem var(--end);
    }
    .reading {
      grid-template-columns: minmax(0, 1fr) minmax(22rem, 30rem);
    }
  }
  /* The shell clips what is too long for it. On paper nothing scrolls. */
  @media screen {
    .goals {
      height: 100%;
      overflow-y: auto;
      overscroll-behavior: contain;
    }
  }
  @media screen and (min-width: 64rem) {
    .goals {
      padding-bottom: 0;
    }
    .list,
    .reading {
      overflow-y: auto;
      /* Half the gap, for a button at the edge and the ring of the focus to reach into. */
      margin: -0.25rem -0.5rem 0;
      padding: 0.25rem 0.5rem var(--end);
    }
  }
</style>
