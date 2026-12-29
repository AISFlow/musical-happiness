<!--
  The check-ins of the goal on the page: the composer, in a sheet from the bottom on a compact
  page, over the history of those posted. An archived goal takes none, nor does a dropped one
  until it is taken up again. What is written of the progress is held here, so that a draft can
  be put in it before the sheet with the composer is open; it is gone with the goal.
-->
<script lang="ts">
  import { GOALS } from '$lib/api/contract-bounds.ts';
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import BottomSheet from '$lib/components/sheet/BottomSheet.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { withDraft } from '$lib/logic/goal-rollup.ts';
  import { wholePercent } from '$lib/logic/goal-view.ts';
  import type { CreateGoalCheckinRequest, GoalCheckin, GoalDetail } from '$lib/state/goal-types.ts';
  import type { GoalsStore } from '$lib/state/goals.svelte.ts';
  import { administers } from '$lib/state/people.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import CheckinComposer from './CheckinComposer.svelte';
  import CheckinTimeline from './CheckinTimeline.svelte';

  interface Props {
    workspace: Workspace;
    store: GoalsStore;
    detail: GoalDetail;
    compact: boolean;
    /** Whether the sheet with the composer is open, on a compact page. */
    sheet: boolean;
    /** Runs a write, and says whether it went through. */
    save: (write: () => Promise<unknown>) => Promise<boolean>;
  }

  let { workspace, store, detail, compact, sheet = $bindable(), save }: Props = $props();

  const uid = $props.id();
  const goal = $derived(detail.view.goal);
  const archived = $derived(goal.archivedAt !== null);
  /** A check-in's light would bring a dropped goal back under way; the server refuses one. */
  const dropped = $derived(goal.status === 'dropped');
  const current = $derived(goal.status === 'dropped' ? 'on_track' : goal.status);
  /** The progress a check-in sets: a goal's own where no key results make it. */
  const manualPercent = $derived(
    detail.view.keyResults.length === 0 ? wholePercent(detail.view.progressPercent) : undefined,
  );

  let progressNote = $state('');
  /** The draft put in it last, which the next one takes the place of. */
  let drafted = '';
  let composer = $state<{ writeOn: () => Promise<void> }>();
  /** The check-in whose removal waits for a yes. */
  let removing = $state<GoalCheckin>();
  let confirming = $state(false);

  /** Puts `text` in the progress and brings the reader to it; `false` where it has no room. */
  export function draft(text: string): boolean {
    const next = withDraft(progressNote, text, { before: drafted, max: GOALS.checkinNoteMaxChars });
    if (next === undefined) return false;
    progressNote = next;
    drafted = text;
    if (compact) sheet = true;
    else void composer?.writeOn();
    return true;
  }

  async function checkIn(request: CreateGoalCheckinRequest): Promise<boolean> {
    const posted = await save(() => store.checkIn(goal.id, request));
    if (posted) [sheet, drafted] = [false, ''];
    return posted;
  }
</script>

{#snippet composing()}
  <CheckinComposer
    bind:this={composer}
    bind:progressNote
    {current}
    {manualPercent}
    previous={detail.view.latestCheckin}
    saving={store.saving}
    onPost={checkIn}
  />
{/snippet}

<section class="checkins" aria-labelledby="{uid}-checkins">
  <h3 id="{uid}-checkins">{m.goals_checkin_title()}</h3>
  {#if archived}
    <p class="muted" data-testid="checkin-archived-notice">
      {m.goals_archived_no_checkins()}
    </p>
  {:else if dropped}
    <div class="dropped" data-testid="checkin-dropped-notice">
      <p class="muted">{m.goals_dropped_no_checkins()}</p>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        disabled={store.saving}
        data-testid="goal-take-up"
        onclick={() => void save(() => store.patch(goal.id, { status: 'on_track' }))}
      >
        {m.goals_take_up()}
      </Button>
    </div>
  {:else if compact}
    <Button class="touch" onclick={() => (sheet = true)} data-testid="checkin-open">
      {m.goals_checkin_open()}
    </Button>
  {:else}
    {@render composing()}
  {/if}
  <h3>{m.goals_timeline_title()}</h3>
  <CheckinTimeline
    checkins={store.checkins}
    hasMore={store.nextCursor !== null}
    authorName={(userId: string) => workspace.userName(userId) ?? '…'}
    canRemove={(checkin: GoalCheckin) =>
      checkin.authorId === workspace.me?.id || administers(workspace)}
    onRemove={(checkin: GoalCheckin) => {
      removing = checkin;
      confirming = true;
    }}
    onMore={() => void store.more()}
  />
</section>

{#if compact && !archived && !dropped}
  <BottomSheet bind:open={sheet} title={m.goals_checkin_title()} subtitle={goal.title}>
    <div class="sheet">
      {@render composing()}
    </div>
  </BottomSheet>
{/if}

<ConfirmDialog
  bind:open={confirming}
  title={m.goals_checkin_delete_confirm()}
  confirmLabel={m.goals_delete()}
  destructive
  onConfirm={() => {
    const checkin = removing;
    if (checkin) void save(() => store.removeCheckin(checkin.goalId, checkin.id));
  }}
/>

<style>
  .checkins {
    grid-area: checkins;
    display: grid;
    gap: 0.75rem;
    align-content: start;
    min-width: 0;
  }
  .dropped {
    display: grid;
    justify-items: start;
    gap: 0.5rem;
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
  @media (min-width: 90rem) {
    .checkins {
      border-inline-start: 1px solid var(--border);
      padding-inline-start: 1.25rem;
    }
  }
</style>
