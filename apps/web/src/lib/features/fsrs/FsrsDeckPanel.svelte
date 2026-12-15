<!--
  Personal FSRS flashcards deck and review host, loaded lazily inside Today's
  reviews (`TodayHubReviewsTab.svelte`). Supports Due/All filtering, keyboard-first
  Cloze & Q/A review sessions, 1-click live permission-verified source jump,
  flashcard creation, and bounded Anki `.tsv` import/export.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';

  import ArrowDownUpIcon from '@lucide/svelte/icons/arrow-down-up';
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
  import LockIcon from '@lucide/svelte/icons/lock';
  import PlayIcon from '@lucide/svelte/icons/play';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import MathText from '$lib/components/math/MathText.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type { FsrsCardView, FsrsSourceJump } from '$lib/state/fsrs-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import CreateFsrsCardDialog from './CreateFsrsCardDialog.svelte';
  import { cardKindLabel, cardStateLabel, sourceKindLabel } from './fsrs-labels.ts';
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
  let filterMode = $state<'due' | 'all'>('due');
  let reviewing = $state(false);
  let createOpen = $state(false);
  let tsvOpen = $state(false);
  let unavailableCardId = $state<string | undefined>(undefined);
  let paperNotice = $state('');
  let alive = true;
  let jumpGen = 0;

  $effect(() => {
    const current = store;
    const _ws = workspaceId;
    untrack(() => {
      alive = true;
      jumpGen += 1;
      reviewing = false;
      unavailableCardId = undefined;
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
    const dueOnly = filterMode === 'due';
    untrack(() => {
      jumpGen += 1;
      unavailableCardId = undefined;
      paperNotice = '';
      void current.load(ws, { dueOnly });
    });
  });

  const dueQueue = $derived(store.cards.filter((card) => card.dueAt <= Date.now()));

  function handleJump(jump: FsrsSourceJump, targetWs: string): void {
    if (!alive || workspaceId !== targetWs) return;
    if (jump.sourceKind === 'paper' && !jump.containerId && jump.targetId) {
      paperNotice = m.fsrs_paper_jump_notice({ id: jump.targetId });
      return;
    }
    onJumpSource(jump, targetWs);
  }

  async function jumpFromCard(card: FsrsCardView): Promise<void> {
    if (!card.source) return;
    const targetWs = workspaceId;
    const gen = ++jumpGen;
    unavailableCardId = undefined;
    paperNotice = '';
    const jump = await store.resolveSource(targetWs, card.id);
    if (!alive || gen !== jumpGen || workspaceId !== targetWs || !jump) return;
    if (!jump.available) {
      unavailableCardId = card.id;
      return;
    }
    handleJump(jump, targetWs);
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
            reviewing = true;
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
      initialQueue={dueQueue}
      onJumpSource={handleJump}
      onReviewed={onChanged}
      onClose={() => {
        reviewing = false;
        void store.reload();
      }}
    />
  {:else}
    <div class="flex items-center gap-1.5" role="group" aria-label={m.fsrs_deck_title()}>
      {#each ['due', 'all'] as const as mode (mode)}
        <button
          type="button"
          aria-pressed={filterMode === mode}
          data-testid="fsrs-filter-{mode}"
          class={[
            'min-h-8 rounded-full border px-3 text-xs font-medium transition-colors roomy:min-h-touch',
            filterMode === mode
              ? 'border-foreground bg-foreground text-background'
              : 'border-border bg-background text-muted-foreground hover:bg-muted',
          ]}
          onclick={() => {
            filterMode = mode;
          }}
        >
          {mode === 'due' ? m.fsrs_filter_due() : m.fsrs_filter_all()}
        </button>
      {/each}
    </div>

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
          {filterMode === 'due' ? m.fsrs_empty_due() : m.fsrs_empty_all()}
        </p>
        <p class="max-w-sm text-xs text-muted-foreground">{m.fsrs_empty_hint()}</p>
      </div>
    {:else}
      <ul class="flex flex-col gap-2.5" data-testid="fsrs-card-list">
        {#each store.cards as card (card.id)}
          {@const busy = store.busyIds.has(card.id)}
          <li
            class="flex flex-col gap-2 rounded-xl border bg-background p-3.5"
            data-testid="fsrs-card-item"
            data-card-id={card.id}
          >
            <div class="flex items-start justify-between gap-2">
              <div class="flex flex-wrap items-center gap-1.5">
                <span class="rounded-full border bg-muted/60 px-2 py-0.5 text-xs font-medium">
                  {cardKindLabel(card.cardKind)}
                </span>
                <span class="rounded-full border px-2 py-0.5 text-xs text-muted-foreground">
                  {cardStateLabel(card.state)}
                </span>
                {#each card.tags as tag (tag)}
                  <span class="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground">
                    #{tag}
                  </span>
                {/each}
              </div>

              <div class="flex shrink-0 items-center gap-1">
                {#if card.source}
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    title={m.fsrs_source_jump()}
                    class="h-7 gap-1 px-2 text-xs text-muted-foreground hover:text-foreground"
                    data-testid="fsrs-card-source-jump"
                    onclick={() => void jumpFromCard(card)}
                  >
                    <ExternalLinkIcon class="size-3.5" aria-hidden="true" />
                    <span>{sourceKindLabel(card.source.kind)}</span>
                  </Button>
                {/if}
                <IconButton
                  label={m.fsrs_delete_card()}
                  disabled={busy}
                  data-testid="fsrs-card-delete"
                  class="size-7 text-muted-foreground hover:text-destructive"
                  onclick={() => void removeCard(card.id)}
                >
                  <Trash2Icon class="size-3.5" />
                </IconButton>
              </div>
            </div>

            <div class="text-sm text-foreground" data-testid="fsrs-card-front">
              <MathText text={card.front} />
            </div>

            {#if unavailableCardId === card.id}
              <p
                class="rounded-md border border-destructive/30 bg-destructive/10 px-2.5 py-1.5 text-xs text-destructive"
                role="alert"
                data-testid="fsrs-source-unavailable"
              >
                {m.fsrs_source_unavailable()}
              </p>
            {/if}
          </li>
        {/each}
      </ul>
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
