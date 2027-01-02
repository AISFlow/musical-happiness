<!--
  The reader's work across the boards of a workspace (`/w/{workspaceId}/my-work`): four lenses
  on their cards, in one list, with the actions that need no opening of the card, on one or on
  several chosen together (my-work-triage.svelte.ts). Only boards are read, and only this
  workspace's (my-work-store.svelte.ts). The reader's own plan of today and focus timer are the
  page's to give (`WorkDay`).
-->
<script lang="ts">
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import { onDestroy, tick, untrack } from 'svelte';
  import { on } from 'svelte/events';
  import { SvelteMap } from 'svelte/reactivity';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import {
    EmptyState,
    PageLoadingSkeleton,
    ProblemAlert,
  } from '$lib/components/page-chrome/index.ts';
  import DelayedPoliteNotice from '$lib/components/wait-notice/DelayedPoliteNotice.svelte';
  import { focusAdrift } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { displayCalendarDate, displayTime, type DisplayContext } from '$lib/logic/format.ts';
  import { claimPatch, donePatch, duePatch, type WorkPatch } from '$lib/logic/my-work-actions.ts';
  import type { BatchAction } from '$lib/logic/my-work-batch.ts';
  import type { WorkItem } from '$lib/logic/my-work.ts';
  import { CARD_BATCH_LIMIT } from '$lib/state/backend.ts';
  import { DeviceToday } from '$lib/state/device-today.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { WorkActions, WorkDay } from './my-work-actions-of.ts';
  import { WORK_LIMITS } from './my-work-read.ts';
  import { MyWorkStore } from './my-work-store.svelte.ts';
  import { boardTitle, cardTitle, LENS_EMPTY, runText } from './my-work-texts.ts';
  import { WorkTriage } from './my-work-triage.svelte.ts';
  import { MyWorkView } from './my-work-view.svelte.ts';
  import MyWorkBatchBar from './MyWorkBatchBar.svelte';
  import MyWorkControls from './MyWorkControls.svelte';
  import MyWorkExport from './MyWorkExport.svelte';
  import MyWorkList from './MyWorkList.svelte';

  interface Props extends WorkDay {
    workspace: Workspace;
    workspaceId: string;
    hrefOf: (boardId: string, cardId: string) => string;
    onOpenCard: (boardId: string, cardId: string) => void;
  }

  let {
    workspace,
    workspaceId,
    hrefOf,
    onOpenCard,
    isPlannedToday,
    onPlanToday,
    onFocusCard,
  }: Props = $props();

  /** How long what came of a press is said, in milliseconds. */
  const SAID_MS = 8000;

  // The screen is made anew for another workspace or reader (`MyWorkPage` keys it).
  // svelte-ignore state_referenced_locally
  const store = new MyWorkStore(workspace, workspaceId);
  const today = new DeviceToday(() => workspace.regional.timeZone);
  // svelte-ignore state_referenced_locally
  const view = new MyWorkView(workspace, store, today);
  // svelte-ignore state_referenced_locally
  const triage = new WorkTriage(workspace, store, view);
  onDestroy(() => {
    store.dispose();
    gone = true;
    clearTimeout(silence);
  });
  nameWindow(() => [m.my_work_title()]);

  /** Its boards are known once the workspace has been entered; until then none is asked for. */
  const here = $derived(workspace.entered === 'ready' && workspace.info?.id === workspaceId);
  $effect(() => {
    if (!here) return;
    untrack(() => void store.load());
    return () => {
      store.stop();
    };
  });

  let scroller = $state<HTMLElement>();
  let above = $state(0);

  const context = $derived<DisplayContext>({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
  });
  const ready = $derived(here && store.status === 'ready');
  const cut = $derived(
    [
      store.boardsLeft > 0 && m.my_work_cut_boards({ count: store.boardsLeft }),
      store.cardsLeft && m.my_work_cut_cards({ count: WORK_LIMITS.cards }),
    ]
      .filter(Boolean)
      .join(' '),
  );

  /** Where the focus was on what has gone: on the row now `at` that place, the lens, or refresh. */
  async function keepFocus(at = Infinity): Promise<void> {
    await tick();
    if (!focusAdrift(scroller)) return;
    const links = [...(scroller?.querySelectorAll<HTMLElement>('[data-index] a') ?? [])];
    const next = links.find((link) => Number(link.closest('li')?.dataset.index) >= at);
    const named = (name: string) =>
      scroller?.querySelector<HTMLElement>(`[data-testid="my-work-${name}"]`);
    const row = next ?? (at < Infinity ? links.at(-1) : undefined);
    (row ?? named(`lens-${view.lens}`) ?? named('refresh'))?.focus({ preventScroll: true });
  }

  /**
   * Changes a card, which may take the focus along: out of the lens at once, or to another
   * place once it is answered, as the one changed last.
   */
  function change(item: WorkItem, patch: WorkPatch | undefined): void {
    if (!patch) return;
    const at = view.entries.findIndex(
      (entry) => entry.kind === 'card' && entry.item.card.id === item.card.id,
    );
    void store.change(item, patch).then(() => keepFocus(at));
    void keepFocus(at);
  }

  let said = $state('');
  let silence: ReturnType<typeof setTimeout> | undefined;
  let gone = false;

  /** Says `text` for a while; what was waited for past the end of the screen is said to nobody. */
  function say(text: string): void {
    if (gone) return;
    said = text;
    clearTimeout(silence);
    silence = setTimeout(() => {
      said = '';
    }, SAID_MS);
  }

  $effect(() => {
    triage.keepShown();
  });

  const sayFull = (): void => {
    say(m.bulk_full({ limit: CARD_BATCH_LIMIT }));
  };

  /** Lets the cards chosen go; a focus on their bar goes to the first of them. */
  function clearChosen(): void {
    const at = view.entries.findIndex(
      (entry) => entry.kind === 'card' && triage.has(entry.item.card.id),
    );
    triage.clear();
    void keepFocus(at);
  }

  const escapes = (root: HTMLElement): (() => void) =>
    on(root, 'keydown', (event) => {
      if (event.key === 'Escape' && !event.defaultPrevented && triage.count > 0) clearChosen();
    });

  async function apply(action: BatchAction): Promise<void> {
    const run = await triage.apply(action);
    if (!run) return;
    say(runText(run));
    await keepFocus(0);
  }

  /**
   * When each card that waits for its turn at the plan was pressed, the oldest first: another
   * tab may be at it, for seconds even. Each day has its own, as it has its own plan: a wait for
   * the day before is none of today's.
   */
  const waitsOf = (_day: string) => new SvelteMap<string, number>();
  // By itself: `date` is read anew each time the page is shown again, on the same day too.
  const planDay = $derived(today.date);
  const waits = $derived(waitsOf(planDay));
  const planningIds = $derived(new Set(waits.keys()));

  async function planToday({ card }: WorkItem): Promise<void> {
    const begun = waits; // the day's own, for this one to end there past midnight too
    if (begun.has(card.id)) return;
    begun.set(card.id, performance.now());
    // Taken away first: the same words said again are heard again.
    said = '';
    try {
      const planned = await onPlanToday?.(card.id);
      const title = cardTitle(card.title);
      // Said of the day it was asked on: what came of it is no news of the next one's plan.
      if (!planned || begun !== waits) return;
      if (planned === 'no-room') say(m.today_plan_no_room({ title }));
      else if (planned === 'refused') say(m.today_plan_not_saved());
      else {
        const { hourCycle } = workspace.regional;
        const time = displayTime(planned.at, { ...context, hourCycle });
        say(m.my_work_plan_added({ title, time }));
      }
    } finally {
      begun.delete(card.id);
    }
  }

  async function focusCard(item: WorkItem): Promise<void> {
    if (!(await onFocusCard?.(item))) return;
    say(m.my_work_focus_started({ title: cardTitle(item.card.title) }));
  }

  const actions: WorkActions = {
    href: ({ card, on }) => hrefOf(on.board.id, card.id),
    open: ({ card, on }) => {
      onOpenCard(on.board.id, card.id);
    },
    choose: ({ card }) => {
      if (!triage.toggle(card.id)) sayFull();
    },
    toggle: (item) => {
      change(item, donePatch(item, store.before(item.card.id)));
    },
    reschedule: (item, preset) => {
      change(item, duePatch(item, preset, today.date, workspace.regional.timeZone));
    },
    claim: (item) => {
      change(item, claimPatch(item, view.reader.me));
    },
    get plan() {
      return onPlanToday && ((item: WorkItem) => void planToday(item));
    },
    get focus() {
      return onFocusCard && ((item: WorkItem) => void focusCard(item));
    },
    nameOf: (userId) => workspace.userName(userId) ?? m['centerPanel.unknown-user'](),
    dateOf: (day) => displayCalendarDate(day, context),
  };
</script>

<div class="screen" bind:this={scroller} {@attach escapes} data-testid="my-work-page">
  <DelayedPoliteNotice
    since={waits.values().next().value}
    message={m.today_plan_updating()}
    testId="my-work-plan-wait"
  />
  <div class="inner">
    <div class="above" bind:offsetHeight={above}>
      <header class="head">
        <h1>{m.my_work_title()}</h1>
        <p class="text-sm text-muted-foreground" data-testid="my-work-status">
          {#if ready && !store.busy}
            {m.my_work_shown({ cards: view.items.length, boards: store.boards.length })}
          {:else if here && store.busy}
            {m.my_work_reading({ answered: store.answered, asked: store.asked })}
          {/if}
        </p>
        {#if ready}
          <MyWorkExport
            {workspace}
            file={{
              items: view.shown,
              reader: view.reader,
              lens: view.lens,
              hrefOf: actions.href,
            }}
          />
        {/if}
        <IconButton
          variant="quiet"
          label={m.my_work_refresh()}
          disabled={!here}
          aria-disabled={store.busy ? 'true' : undefined}
          class="aria-disabled:opacity-50"
          data-testid="my-work-refresh"
          onclick={() => void store.load()}
        >
          <RefreshCwIcon aria-hidden="true" />
        </IconButton>
      </header>

      {#if workspace.entered === 'failed'}
        <ProblemAlert
          detail={m.my_work_enter_failed()}
          onRetry={() => void workspace.enter(workspaceId, true)}
          testId="my-work-enter-failed"
        />
      {:else if here && store.status === 'failed'}
        <ProblemAlert
          detail={m.my_work_failed_all()}
          onRetry={() => void store.load().then(() => keepFocus())}
          testId="my-work-failed"
        />
      {:else if ready}
        {#if store.failed.length > 0}
          <ProblemAlert
            tone="warning"
            detail={m.my_work_failed({
              boards: store.failed.map(({ title }) => boardTitle(title)).join(', '),
            })}
            onRetry={() => void store.load('failed').then(() => keepFocus())}
            testId="my-work-partly"
          />
        {/if}
        {#if cut}
          <ProblemAlert
            tone="info"
            title={m.my_work_cut_title()}
            detail={cut}
            testId="my-work-cut"
          />
        {/if}
        <MyWorkControls
          {view}
          boards={store.boards}
          locale={workspace.locale}
          busy={triage.run !== undefined}
          onChooseShown={() => {
            if (!triage.chooseShown()) sayFull();
          }}
        />
      {/if}
    </div>

    {#if ready}
      {#if view.entries.length > 0}
        <MyWorkList
          entries={view.entries}
          lens={view.lens}
          {scroller}
          {above}
          reader={view.reader}
          {context}
          saving={store.saving}
          {planningIds}
          busy={triage.run !== undefined}
          isChosen={(cardId: string) => triage.has(cardId)}
          isPlanned={(cardId: string) => isPlannedToday?.(cardId) ?? false}
          {actions}
        />
      {:else if store.boards.length === 0}
        <EmptyState title={m.my_work_no_boards()} testId="my-work-empty" />
      {:else if view.narrowed}
        <EmptyState title={m.my_work_empty_found()} testId="my-work-empty">
          {#snippet action()}
            <Button
              variant="outline"
              class="roomy:min-h-touch"
              data-testid="my-work-clear"
              onclick={() => {
                view.clear();
              }}
            >
              {m.my_work_clear()}
            </Button>
          {/snippet}
        </EmptyState>
      {:else}
        <EmptyState title={LENS_EMPTY[view.lens]()} testId="my-work-empty" />
      {/if}
      <div class="dock">
        <p role="status" class={{ said }} data-testid="my-work-said">{said}</p>
        {#if triage.count > 0 || triage.run}
          <MyWorkBatchBar
            {triage}
            today={today.date}
            locale={workspace.locale}
            onApply={(action: BatchAction) => void apply(action)}
            onClear={clearChosen}
          />
        {/if}
      </div>
    {:else if workspace.entered !== 'failed' && store.status !== 'failed'}
      <PageLoadingSkeleton rows={6} testId="my-work-loading" />
    {/if}
  </div>
</div>

<style>
  .screen {
    height: 100%;
    overflow-y: auto;
    overscroll-behavior: contain;
    container: my-work / inline-size;
  }

  .inner {
    max-width: 112rem;
    padding: 0 1rem calc(1rem + var(--safe-bottom) + var(--keyboard));
    margin-inline: auto;
  }

  /* All the room over the list is this block's own, for `above` to be where the list begins. */
  .above {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    padding-block: 0.75rem;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.75rem;
  }

  .head p {
    flex: 1;
    font-variant-numeric: tabular-nums;
  }

  h1 {
    font-size: 1.375rem;
    font-weight: 600;
  }

  /* Over the end of the list while there is more of it, and after it at its end. */
  .dock {
    position: sticky;
    bottom: calc(0.5rem + max(var(--safe-bottom), var(--keyboard)));
    z-index: 10;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.375rem;
    margin-top: 0.75rem;
  }

  .said {
    justify-self: center;
    padding: 0.25rem 0.625rem;
    border-radius: 0.375rem;
    background: var(--foreground);
    color: var(--background);
    font-size: 0.8125rem;
  }

  @container my-work (max-width: 30rem) {
    .inner {
      padding-inline: 0.5rem;
    }
  }
</style>
