<!--
  The goals of a workspace (`/w/{workspaceId}/goals`): the alignment tree with
  the period and status pills above it, the goal selected with its key results,
  and its weekly check-ins. Three panes side by side on a wide screen (from
  1440px), two on a laptop (from 1024px: the check-ins under the goal), and one
  over another below that, where the goal replaces the list and the check-in is
  written in a sheet from the bottom on a compact page.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import BottomSheet from '$lib/components/sheet/BottomSheet.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { page } from '$lib/layout/room.svelte.ts';
  import { alignmentOrder, statusCounts, wholePercent } from '$lib/logic/goal-view.ts';
  import type {
    CheckinStatus,
    CreateGoalCheckinRequest,
    CreateGoalRequest,
    CreateKeyResultRequest,
    GoalCheckin,
    KeyResultView,
  } from '$lib/state/goal-types.ts';
  import { GoalsStore } from '$lib/state/goals.svelte.ts';
  import { administers } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import CheckinComposer from './CheckinComposer.svelte';
  import CheckinTimeline from './CheckinTimeline.svelte';
  import GoalCard from './GoalCard.svelte';
  import GoalDetailPane from './GoalDetailPane.svelte';
  import GoalFormDialog from './GoalFormDialog.svelte';
  import GoalsToolbar from './GoalsToolbar.svelte';
  import KeyResultFormDialog from './KeyResultFormDialog.svelte';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    /** The goal the address names. */
    goalId: string | undefined;
    goalHref: (goalId: string | undefined) => string;
    containerHref: (containerId: string) => string;
    onGoal: (goalId: string | undefined) => void;
    onOpenContainer: (containerId: string) => void;
  }

  let { workspace, workspaceId, goalId, goalHref, containerHref, onGoal, onOpenContainer }: Props =
    $props();

  const uid = $props.id();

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
  const placed = $derived(alignmentOrder(goals));
  const counts = $derived(statusCounts(store.statusPool));
  const detail = $derived(store.detail?.view.goal.id === goalId ? store.detail : undefined);
  const archived = $derived(detail !== undefined && detail.view.goal.archivedAt !== null);
  /** A check-in's light would bring a dropped goal back under way; the server refuses one. */
  const dropped = $derived(detail?.view.goal.status === 'dropped');
  /** The progress a check-in sets: a goal's own where no key results make it. */
  const manualPercent = $derived(
    detail?.view.keyResults.length === 0 ? wholePercent(detail.view.progressPercent) : undefined,
  );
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
  let deleting = $state(false);
  /** The key result or check-in whose removal waits for a yes. */
  let removingKr = $state<KeyResultView>();
  let confirmKr = $state(false);
  let removingCheckin = $state<GoalCheckin>();
  let confirmCheckin = $state(false);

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

  async function checkIn(request: CreateGoalCheckinRequest): Promise<boolean> {
    const id = detail?.view.goal.id;
    if (!id) return false;
    const posted = await saved(() => store.checkIn(id, request));
    if (posted) sheet = false;
    return posted;
  }

  function canRemove(checkin: GoalCheckin): boolean {
    return checkin.authorId === workspace.me?.id || administers(workspace);
  }

  const current = $derived<CheckinStatus>(
    detail && detail.view.goal.status !== 'dropped' ? detail.view.goal.status : 'on_track',
  );
</script>

{#snippet composer(previous: GoalCheckin | null)}
  <CheckinComposer {current} {manualPercent} {previous} saving={store.saving} onPost={checkIn} />
{/snippet}

<div
  class="goals"
  data-testid="goals-page"
  data-selected={detail ? 'true' : 'false'}
  data-compact={compact ? 'true' : 'false'}
>
  <header class="top">
    <GoalsToolbar
      periods={store.list?.periods ?? []}
      period={store.query.period}
      status={store.query.status === 'dropped' ? undefined : store.query.status}
      includeArchived={store.query.includeArchived === true}
      {counts}
      activeCount={store.list?.activeCount ?? 0}
      activeLimit={store.list?.activeLimit ?? 200}
      onPeriod={(period: string | undefined) => void store.load({ ...store.query, period })}
      onStatus={(status: CheckinStatus | undefined) => void store.load({ ...store.query, status })}
      onIncludeArchived={(includeArchived: boolean) =>
        void store.load({ ...store.query, includeArchived: includeArchived || undefined })}
      onSearch={(q: string) => void store.load({ ...store.query, q: q || undefined })}
      onNew={() => {
        goalFormMode = 'new';
        goalFormOpen = true;
      }}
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
        {store.query.q || store.query.status || store.query.period
          ? m.goals_empty_filtered()
          : m.goals_empty()}
      </p>
    {:else}
      <ul>
        {#each placed as { view, depth } (view.goal.id)}
          <li>
            <GoalCard
              {view}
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
  </section>

  {#if detail}
    <section class="checkins" aria-labelledby="{uid}-checkins">
      <h3 id="{uid}-checkins">{m.goals_checkin_title()}</h3>
      {#if archived}
        <p class="muted" data-testid="checkin-archived-notice">
          {m.goals_archived_no_checkins()}
        </p>
      {:else if dropped}
        <div class="failed-load" data-testid="checkin-dropped-notice">
          <p class="muted">{m.goals_dropped_no_checkins()}</p>
          <Button
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            disabled={store.saving}
            data-testid="goal-take-up"
            onclick={() =>
              void saved(() => store.patch(detail.view.goal.id, { status: 'on_track' }))}
          >
            {m.goals_take_up()}
          </Button>
        </div>
      {:else if compact}
        <Button class="touch" onclick={() => (sheet = true)} data-testid="checkin-open">
          {m.goals_checkin_open()}
        </Button>
      {:else}
        {@render composer(detail.view.latestCheckin)}
      {/if}
      <h3>{m.goals_timeline_title()}</h3>
      <CheckinTimeline
        checkins={store.checkins}
        hasMore={store.nextCursor !== null}
        authorName={(userId: string) => workspace.userName(userId) ?? '…'}
        {canRemove}
        onRemove={(checkin: GoalCheckin) => {
          removingCheckin = checkin;
          confirmCheckin = true;
        }}
        onMore={() => void store.more()}
      />
    </section>
  {/if}
</div>

{#if compact && detail && !archived && !dropped}
  <BottomSheet bind:open={sheet} title={m.goals_checkin_title()} subtitle={detail.view.goal.title}>
    <div class="sheet">
      {@render composer(detail.view.latestCheckin)}
    </div>
  </BottomSheet>
{/if}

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
  <ConfirmDialog
    bind:open={confirmCheckin}
    title={m.goals_checkin_delete_confirm()}
    confirmLabel={m.goals_delete()}
    destructive
    onConfirm={() => {
      const checkin = removingCheckin;
      if (checkin) void saved(() => store.removeCheckin(checkin.goalId, checkin.id));
    }}
  />
{/if}

<style>
  /* A load that failed, or a dropped goal: a line, and what to do about it under it. */
  .failed-load {
    display: grid;
    justify-items: start;
    gap: 0.5rem;
  }
  .goals {
    display: grid;
    gap: 1rem;
    align-content: start;
    width: 100%;
    max-width: 112rem;
    margin-inline: auto;
    padding: 1rem;
    grid-template-columns: minmax(0, 1fr);
    grid-template-areas: 'top' 'list' 'detail' 'checkins';
  }
  .top {
    grid-area: top;
  }
  .list {
    grid-area: list;
  }
  .detail {
    grid-area: detail;
    min-width: 0;
  }
  .checkins {
    grid-area: checkins;
    display: grid;
    gap: 0.75rem;
    align-content: start;
    min-width: 0;
  }
  .list ul {
    display: grid;
    gap: 0.5rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  h3 {
    margin: 0;
    font-size: 1rem;
    font-weight: 500;
  }
  .muted {
    margin: 0;
    font-size: 0.875rem;
    color: var(--muted-foreground);
  }
  .sheet {
    padding: 1rem;
  }
  .goals :global(.back),
  .goals :global(.touch) {
    min-height: 2.75rem;
  }
  /* One over another: the goal takes the list's place, with a way back. */
  @media (max-width: 63.99rem) {
    .goals[data-selected='true'] .list,
    .goals[data-selected='false'] .detail {
      display: none;
    }
  }
  @media (min-width: 64rem) {
    .goals {
      grid-template-columns: minmax(17rem, 22rem) minmax(0, 1fr);
      grid-template-areas: 'top top' 'list detail' 'list checkins';
      grid-template-rows: auto auto 1fr;
    }
    .detail :global(.back) {
      display: none;
    }
  }
  @media (min-width: 90rem) {
    .goals {
      grid-template-columns: minmax(18rem, 24rem) minmax(0, 1fr) minmax(20rem, 28rem);
      grid-template-areas: 'top top top' 'list detail checkins';
      grid-template-rows: auto 1fr;
    }
    .checkins {
      border-inline-start: 1px solid var(--border);
      padding-inline-start: 1.25rem;
    }
  }
  @media (min-width: 120rem) {
    .goals {
      grid-template-columns: minmax(20rem, 26rem) minmax(0, 1fr) minmax(22rem, 30rem);
      gap: 1.25rem;
      padding: 1.25rem 1.5rem;
    }
  }
</style>
