<!--
  Personal FSRS flashcards deck and review host, loaded lazily inside Today's
  reviews (`TodayHubReviewsTab.svelte`). Supports All/Due/Hard/New filtering, tags and
  search with a Markdown and a printable export of what is shown (`FsrsDeckToolbar`), the
  days ahead (`FsrsForecastPanel`), the leeches (`FsrsLeechPanel`), keyboard-first Cloze &
  Q/A review sessions of the due cards or of the leeches, 1-click live permission-verified
  source jump, flashcard creation and editing, and bounded Anki `.tsv` import/export.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';

  import ArrowDownUpIcon from '@lucide/svelte/icons/arrow-down-up';
  import LockIcon from '@lucide/svelte/icons/lock';
  import PlayIcon from '@lucide/svelte/icons/play';
  import PlusIcon from '@lucide/svelte/icons/plus';

  import { FSRS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { dateOfInstant } from '$lib/logic/dates.ts';
  import { filterDeck, leechesOf, topTags, type DeckFilter } from '$lib/logic/fsrs-deck-filter.ts';
  import { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type { FsrsCardView, FsrsSourceJump } from '$lib/state/fsrs-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import CreateFsrsCardDialog from './CreateFsrsCardDialog.svelte';
  import EditFsrsCardDialog from './EditFsrsCardDialog.svelte';
  import FsrsCardRows from './FsrsCardRows.svelte';
  import FsrsDeckToolbar from './FsrsDeckToolbar.svelte';
  import FsrsForecastPanel from './FsrsForecastPanel.svelte';
  import FsrsLeechPanel from './FsrsLeechPanel.svelte';
  import FsrsReviewSession from './FsrsReviewSession.svelte';
  import FsrsTsvDialog from './FsrsTsvDialog.svelte';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    onJumpSource: (jump: FsrsSourceJump, targetWs: string) => void;
    onChanged?: (() => void) | undefined;
    /** Beside the deck's actions: the Migration Hub's link for an Anki deck. */
    quickImport?: Snippet | undefined;
  }

  let { workspace, workspaceId, onJumpSource, onChanged, quickImport }: Props = $props();

  const store = $derived(new FsrsStore(workspace));
  const offline = $derived(workspace.backend.offline);
  /** The reviews given here without a connection, which the server does not have yet. */
  const waiting = $derived(
    offline?.waiting.filter((one) => one.kind === 'fsrs_review' && one.workspaceId === workspaceId)
      .length ?? 0,
  );
  let filter = $state<DeckFilter>('due');
  let search = $state('');
  let tag = $state<string | undefined>();
  /** The server tells what is due; the other filters are read off the whole deck. */
  const dueOnly = $derived(filter === 'due');
  /** The session under way: of the due cards, or of the leeches alone. */
  let reviewing = $state<'due' | 'leeches' | undefined>();
  let createOpen = $state(false);
  let tsvOpen = $state(false);
  let editOpen = $state(false);
  let edited = $state.raw<FsrsCardView | undefined>();
  let forecastOpen = $state(false);
  let leechesOpen = $state(false);
  /** The card whose source could not be opened, and the list it was asked for in. */
  let unavailable = $state<{ cardId: string; from: 'rows' | 'leeches' } | undefined>();
  let paperNotice = $state('');
  let alive = true;
  let jumpGen = 0;

  $effect(() => {
    const current = store;
    const _ws = workspaceId;
    untrack(() => {
      alive = true;
      jumpGen += 1;
      reviewing = undefined;
      // The card being edited and the tag picked are of the workspace left.
      editOpen = false;
      edited = undefined;
      tag = undefined;
      unavailable = undefined;
      paperNotice = '';
    });
    return () => {
      alive = false;
      jumpGen += 1;
      current.close();
    };
  });

  $effect(() => {
    const current = store;
    const ws = workspaceId;
    const query = { dueOnly, limit: FSRS.listLimitMax };
    untrack(() => {
      jumpGen += 1;
      unavailable = undefined;
      paperNotice = '';
      void current.load(ws, query);
    });
  });

  // The connection is back, or the reviews that waited are sent: the server's deck, and its counts.
  let syncedBefore = untrack(() => offline?.synced);
  $effect(() => {
    if (offline?.synced === syncedBefore) return;
    syncedBefore = offline?.synced;
    untrack(() => {
      void store.reload();
      onChanged?.();
    });
  });

  const shown = $derived(filterDeck(store.cards, filter, search, tag));
  const tags = $derived(topTags(store.cards, tag));
  const leeches = $derived(leechesOf(store.cards));
  const dueQueue = $derived(store.cards.filter((card) => card.dueAt <= Date.now()));

  function handleJump(jump: FsrsSourceJump, targetWs: string): void {
    if (!alive || workspaceId !== targetWs) return;
    if (jump.sourceKind === 'paper' && !jump.containerId && jump.targetId) {
      paperNotice = m.fsrs_paper_jump_notice({ id: jump.targetId });
      return;
    }
    onJumpSource(jump, targetWs);
  }

  async function jumpFromCard(card: FsrsCardView, from: 'rows' | 'leeches'): Promise<void> {
    if (!card.source) return;
    const targetWs = workspaceId;
    const gen = ++jumpGen;
    unavailable = undefined;
    paperNotice = '';
    const jump = await store.resolveSource(targetWs, card.id);
    if (!alive || gen !== jumpGen || workspaceId !== targetWs || !jump) return;
    if (!jump.available) {
      unavailable = { cardId: card.id, from };
      return;
    }
    handleJump(jump, targetWs);
  }

  /** Starts a review. A source still being looked up for the list does not open over it. */
  function review(cards: 'due' | 'leeches'): void {
    jumpGen += 1;
    unavailable = undefined;
    reviewing = cards;
  }

  /** Opens the editor. A source still being looked up does not leave with what is typed in it. */
  function editCard(card: FsrsCardView): void {
    jumpGen += 1;
    edited = card;
    editOpen = true;
  }

  async function removeCard(cardId: string): Promise<void> {
    const targetWs = workspaceId;
    const removed = await store.remove(targetWs, cardId);
    if (removed && alive && workspaceId === targetWs) onChanged?.();
  }
</script>

<section
  class="fsrs-deck-panel flex flex-col gap-4 border-t pt-6"
  aria-label={m.fsrs_deck_title()}
  data-testid="fsrs-deck-panel"
>
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div class="min-w-0">
      <div class="flex flex-wrap items-center gap-2">
        <h2 class="text-lg font-semibold tracking-tight text-foreground">{m.fsrs_deck_title()}</h2>
        {#if store.status === 'ready'}
          <span
            class="rounded-full border bg-muted/50 px-2.5 py-0.5 text-xs font-medium text-foreground tabular-nums"
            data-testid="fsrs-deck-summary"
          >
            {m.fsrs_due_summary({ due: store.dueCount, total: store.totalCount })}
          </span>
        {/if}
        {#if waiting > 0}
          <span
            class="rounded-full border bg-muted/50 px-2.5 py-0.5 text-xs font-medium text-foreground tabular-nums"
            role="status"
            data-testid="fsrs-offline-waiting"
          >
            {waiting === 1
              ? m.offline_reviews_waiting_one()
              : m.offline_reviews_waiting({ count: waiting })}
          </span>
        {/if}
      </div>
      <p class="mt-0.5 text-sm text-muted-foreground">{m.fsrs_deck_subtitle()}</p>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      {#if !reviewing && dueQueue.length > 0}
        <Button
          type="button"
          size="sm"
          class="gap-1.5 roomy:min-h-touch"
          data-testid="fsrs-start-review"
          onclick={() => {
            review('due');
          }}
        >
          <PlayIcon class="size-3.5" aria-hidden="true" />
          {m.fsrs_start_review({ count: dueQueue.length })}
        </Button>
      {/if}
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={!store.canUseFsrs}
        class="gap-1.5 roomy:min-h-touch"
        data-testid="fsrs-open-create"
        onclick={() => {
          createOpen = true;
        }}
      >
        <PlusIcon class="size-3.5" aria-hidden="true" />
        {m.fsrs_new_card()}
      </Button>
      <Button
        type="button"
        variant="outline"
        size="sm"
        class="gap-1.5 roomy:min-h-touch"
        data-testid="fsrs-open-tsv"
        onclick={() => {
          tsvOpen = true;
        }}
      >
        <ArrowDownUpIcon class="size-3.5" aria-hidden="true" />
        {m.fsrs_tsv_io()}
      </Button>
      {@render quickImport?.()}
    </div>
  </div>

  {#if !store.canUseFsrs}
    <div
      class="flex items-start gap-2 rounded-lg border bg-muted/60 px-3 py-2 text-xs text-muted-foreground"
      role="status"
      data-testid="fsrs-plan-readonly"
    >
      <LockIcon class="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
      <span>{m.fsrs_plan_readonly()}</span>
    </div>
  {/if}

  {#if paperNotice}
    <div
      class="rounded-lg border bg-muted/50 px-3 py-2 text-xs text-foreground"
      role="status"
      data-testid="fsrs-paper-notice"
    >
      {paperNotice}
    </div>
  {/if}

  {#if reviewing}
    <FsrsReviewSession
      {store}
      {workspaceId}
      locale={workspace.locale}
      initialQueue={reviewing === 'leeches' ? leeches : dueQueue}
      onJumpSource={handleJump}
      onReviewed={() => {
        // What the reviews change elsewhere is read once the server has them.
        if (waiting === 0) onChanged?.();
      }}
      onClose={() => {
        reviewing = undefined;
        void store.reload();
      }}
    />
  {:else}
    {#if store.status !== 'failed' && store.totalCount > 0}
      <FsrsForecastPanel
        bind:open={forecastOpen}
        cards={store.cards}
        total={store.totalCount}
        {dueOnly}
        ready={store.status === 'ready'}
        locale={workspace.locale}
        timeZone={workspace.regional.timeZone}
        onReadAll={() => {
          filter = 'all';
        }}
      />
    {/if}
    {#if store.status !== 'failed' && leeches.length > 0}
      <FsrsLeechPanel
        bind:open={leechesOpen}
        {leeches}
        loaded={store.cards.length}
        total={dueOnly ? store.dueCount : store.totalCount}
        {dueOnly}
        ready={store.status === 'ready'}
        canEdit={store.canUseFsrs}
        busyIds={store.busyIds}
        unavailableId={unavailable?.from === 'leeches' ? unavailable.cardId : undefined}
        locale={workspace.locale}
        onJump={(card: FsrsCardView) => void jumpFromCard(card, 'leeches')}
        onEdit={editCard}
        onDrill={() => {
          review('leeches');
        }}
      />
    {/if}

    <FsrsDeckToolbar
      bind:filter
      bind:search
      bind:tag
      {tags}
      {shown}
      loaded={store.cards.length}
      total={dueOnly ? store.dueCount : store.totalCount}
      ready={store.status === 'ready'}
      today={() => dateOfInstant(Date.now(), workspace.regional.timeZone)}
    />

    {#if store.status === 'loading' && store.cards.length === 0}
      <p class="py-6 text-center text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
    {:else if store.status === 'failed'}
      <div class="flex flex-col items-center gap-2 py-6 text-center" role="alert">
        <p class="text-sm text-muted-foreground">{m.app_problem_load()}</p>
        <Button variant="outline" size="sm" onclick={() => void store.reload()}>
          {m.app_retry()}
        </Button>
      </div>
    {:else if store.cards.length === 0}
      <div
        class="flex flex-col items-center gap-1.5 rounded-xl border border-dashed py-8 text-center"
        data-testid="fsrs-deck-empty"
      >
        <p class="text-sm font-medium text-foreground">
          {dueOnly ? m.fsrs_empty_due() : m.fsrs_empty_all()}
        </p>
        <p class="max-w-sm text-xs text-muted-foreground">{m.fsrs_empty_hint()}</p>
      </div>
    {:else if shown.length === 0}
      <p
        class="rounded-xl border border-dashed py-8 text-center text-sm text-muted-foreground"
        data-testid="fsrs-deck-filtered-empty"
      >
        {m.fsrs_empty_filtered()}
      </p>
    {:else}
      <FsrsCardRows
        cards={shown}
        choice={`${filter}\n${tag ?? ''}\n${search}`}
        busyIds={store.busyIds}
        unavailableId={unavailable?.from === 'rows' ? unavailable.cardId : undefined}
        canEdit={store.canUseFsrs}
        onJump={(card: FsrsCardView) => void jumpFromCard(card, 'rows')}
        onEdit={editCard}
        onRemove={(cardId: string) => void removeCard(cardId)}
      />
    {/if}
  {/if}
</section>

<CreateFsrsCardDialog
  bind:open={createOpen}
  {workspace}
  {workspaceId}
  {store}
  onCreated={() => {
    onChanged?.();
  }}
/>

<EditFsrsCardDialog bind:open={editOpen} {workspaceId} {store} card={edited} />

<FsrsTsvDialog
  bind:open={tsvOpen}
  {store}
  {workspaceId}
  onImported={() => {
    onChanged?.();
  }}
/>

<style>
  .fsrs-deck-panel {
    margin-top: 1.5rem;
  }
</style>
