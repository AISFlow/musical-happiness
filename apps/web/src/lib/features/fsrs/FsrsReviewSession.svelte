<!--
  Keyboard-first FSRS flashcard review session (`Space` to reveal, `1`–`4` to
  rate, strictly guarded when typing inside inputs or during IME composition),
  paired with 1-click live permission-verified source jump and lazy KaTeX math. Every
  answer is timed and counted, and the session ends on what it came to
  (`FsrsSessionSummary`).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
  import LockIcon from '@lucide/svelte/icons/lock';

  import MathText from '$lib/components/math/MathText.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { missedCards, sessionStats, type SessionAnswer } from '$lib/logic/fsrs-session.ts';
  import type { FsrsStore } from '$lib/state/fsrs.svelte.ts';
  import type { FsrsCardView, FsrsRating, FsrsSourceJump } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { cardKindLabel, cardStateLabel, sourceKindLabel } from './fsrs-labels.ts';
  import FsrsClozeText from './FsrsClozeText.svelte';
  import FsrsRatingBar from './FsrsRatingBar.svelte';
  import FsrsSessionSummary from './FsrsSessionSummary.svelte';

  interface Props {
    store: FsrsStore;
    workspaceId: string;
    locale: string;
    initialQueue: readonly FsrsCardView[];
    onJumpSource: (jump: FsrsSourceJump, targetWs: string) => void;
    onClose: () => void;
    onReviewed?: (() => void) | undefined;
    /** Milliseconds on a clock that never goes back, by which the answers are timed. */
    now?: () => number;
  }

  let {
    store,
    workspaceId,
    locale,
    initialQueue,
    onJumpSource,
    onClose,
    onReviewed,
    now = () => performance.now(),
  }: Props = $props();

  let queue = $state.raw<FsrsCardView[]>(untrack(() => [...initialQueue]));
  let index = $state(0);
  let answers = $state.raw<readonly SessionAnswer<FsrsCardView>[]>([]);
  let revealed = $state(false);
  let sourceErrorTarget = $state<{ ws: string; cardId: string; message: string }>();
  let jumpingTarget = $state<{ ws: string; cardId: string }>();
  let alive = true;
  let jumpGen = 0;
  /** When the card now shown was, by `now`. */
  let shownAt = untrack(() => now());

  const stats = $derived(sessionStats(answers));
  const missed = $derived(missedCards(answers));
  const current = $derived<FsrsCardView | undefined>(queue[index]);
  const busy = $derived(current ? store.busyIds.has(current.id) : false);
  const jumping = $derived(
    current !== undefined &&
      jumpingTarget?.ws === workspaceId &&
      jumpingTarget.cardId === current.id,
  );
  const sourceError = $derived(
    current !== undefined &&
      sourceErrorTarget?.ws === workspaceId &&
      sourceErrorTarget.cardId === current.id
      ? sourceErrorTarget.message
      : '',
  );

  $effect(() => {
    const _ws = workspaceId;
    alive = true;
    jumpGen += 1;
    return () => {
      alive = false;
      jumpGen += 1;
    };
  });

  $effect(() => {
    const _cardId = current?.id;
    jumpGen += 1;
  });

  function isTypingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target.isContentEditable) return true;
    const tag = target.tagName;
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
  }

  function reveal(): void {
    if (!current || revealed) return;
    revealed = true;
  }

  async function submitRating(rating: FsrsRating): Promise<void> {
    const card = current;
    if (!card || !revealed || busy || !store.canUseFsrs) return;
    const targetWs = workspaceId;
    const ms = now() - shownAt;
    const result = await store.review(targetWs, card.id, rating);
    if (!result || !alive || workspaceId !== targetWs || queue.at(index)?.id !== card.id) return;
    answers = [...answers, { card: result.card, rating, ms }];
    shownAt = now();
    onReviewed?.();
    jumpGen += 1;
    jumpingTarget = undefined;
    revealed = false;
    sourceErrorTarget = undefined;
    if (rating === 'again') {
      // Re-queue lapsed/learning card at the end of the session so the learner practices it again.
      queue = [...queue.slice(0, index), ...queue.slice(index + 1), result.card];
    } else {
      index += 1;
    }
  }

  /** Another round, of the cards missed in this one. */
  function reviewMissed(): void {
    if (missed.length === 0 || !store.canUseFsrs) return;
    queue = missed;
    index = 0;
    answers = [];
    revealed = false;
    shownAt = now();
  }

  async function jumpToSource(): Promise<void> {
    const card = current;
    if (!card?.source || jumping) return;
    const targetWs = workspaceId;
    const targetCardId = card.id;
    const gen = ++jumpGen;
    jumpingTarget = { ws: targetWs, cardId: targetCardId };
    sourceErrorTarget = undefined;
    try {
      const jump = await store.resolveSource(targetWs, targetCardId);
      if (
        !alive ||
        gen !== jumpGen ||
        workspaceId !== targetWs ||
        current?.id !== targetCardId ||
        !jump
      ) {
        return;
      }
      if (!jump.available) {
        sourceErrorTarget = {
          ws: targetWs,
          cardId: targetCardId,
          message: m.fsrs_source_unavailable(),
        };
        return;
      }
      onJumpSource(jump, targetWs);
    } finally {
      if (alive && gen === jumpGen) jumpingTarget = undefined;
    }
  }

  function onkeydown(event: KeyboardEvent): void {
    if (!current || isComposing(event) || event.defaultPrevented) return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    if (isTypingTarget(event.target)) return;
    if (document.querySelector('[role="dialog"]')) return;

    if (event.code === 'Space' || event.key === ' ') {
      if (event.target instanceof Element && event.target.closest('button, a, [role="button"]')) {
        return;
      }
      if (!revealed) {
        event.preventDefault();
        reveal();
      }
      return;
    }
    if (!revealed || busy || !store.canUseFsrs) return;
    const ratingMap: Record<string, FsrsRating> = {
      '1': 'again',
      '2': 'hard',
      '3': 'good',
      '4': 'easy',
    };
    const chosen = ratingMap[event.key];
    if (chosen) {
      event.preventDefault();
      void submitRating(chosen);
    }
  }
</script>

<svelte:window {onkeydown} />

<div class="flex flex-col gap-4" data-testid="fsrs-review-session">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <Button
      type="button"
      variant="ghost"
      size="sm"
      class="gap-1.5 roomy:min-h-touch"
      data-testid="fsrs-review-back"
      onclick={onClose}
    >
      <ArrowLeftIcon class="size-4" aria-hidden="true" />
      {m.fsrs_review_back_to_deck()}
    </Button>
    {#if current}
      <div class="flex flex-wrap items-center gap-2 text-xs text-muted-foreground tabular-nums">
        {#if stats.total > 0}
          <span data-testid="fsrs-session-live">
            {m.fsrs_session_recalled({ passed: stats.passed, total: stats.total })}
          </span>
        {/if}
        <span
          class="rounded-full border bg-muted/50 px-2.5 py-0.5 font-medium"
          data-testid="fsrs-review-progress"
        >
          {m.fsrs_review_progress({ current: index + 1, total: queue.length })}
        </span>
      </div>
    {/if}
  </div>

  {#if !store.canUseFsrs}
    <div
      class="flex items-start gap-2 rounded-lg border bg-muted/60 px-3 py-2 text-xs text-muted-foreground"
      role="status"
      data-testid="fsrs-review-plan-readonly"
    >
      <LockIcon class="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
      <span>{m.fsrs_plan_readonly()}</span>
    </div>
  {/if}

  {#if !current}
    <FsrsSessionSummary
      {stats}
      missed={missed.length}
      canReview={store.canUseFsrs}
      {locale}
      onReviewMissed={reviewMissed}
      {onClose}
    />
  {:else}
    <article
      class="fsrs-review-card flex flex-col gap-4 rounded-xl border bg-background p-4 shadow-xs"
      data-testid="fsrs-review-card"
      data-card-id={current.id}
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-1.5">
          <span
            class="rounded-full border bg-muted/60 px-2 py-0.5 text-xs font-medium text-foreground"
          >
            {cardKindLabel(current.cardKind)}
          </span>
          <span class="rounded-full border px-2 py-0.5 text-xs text-muted-foreground">
            {cardStateLabel(current.state)}
          </span>
          {#each new Set(current.tags) as tag (tag)}
            <span class="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground">
              #{tag}
            </span>
          {/each}
        </div>

        {#if current.source}
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={jumping}
            title={m.fsrs_source_jump()}
            class="h-8 gap-1.5 text-xs roomy:min-h-touch"
            data-testid="fsrs-source-jump-chip"
            onclick={() => void jumpToSource()}
          >
            <ExternalLinkIcon class="size-3.5" aria-hidden="true" />
            <span>
              {sourceKindLabel(current.source.kind)}{#if current.source.pageNumber}
                · {m.fsrs_source_page({
                  page: current.source.pageNumber,
                })}{/if}{#if current.source.sectionAnchor}
                · {current.source.sectionAnchor}{/if}
            </span>
          </Button>
        {/if}
      </div>

      {#if sourceError}
        <p
          class="rounded-md border border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          role="alert"
          data-testid="fsrs-source-unavailable"
        >
          {sourceError}
        </p>
      {/if}

      <div class="fsrs-review-front min-h-24 py-2 text-base text-foreground">
        <FsrsClozeText
          cardKind={current.cardKind}
          front={current.front}
          clozeIndex={current.clozeIndex}
          {revealed}
          testId="fsrs-review-front"
        />
      </div>

      {#if revealed && current.back.trim() !== ''}
        <div
          class="fsrs-review-back border-t pt-4 text-sm leading-relaxed text-foreground"
          data-testid="fsrs-review-back-content"
        >
          <MathText text={current.back} />
        </div>
      {/if}

      {#if revealed && current.source?.quote}
        <blockquote
          class="border-l-2 border-border pl-3 text-xs text-muted-foreground italic"
          data-testid="fsrs-review-quote"
        >
          <MathText text={current.source.quote} />
        </blockquote>
      {/if}
    </article>

    <FsrsRatingBar
      {revealed}
      intervals={current.nextIntervals}
      {locale}
      {busy}
      disabled={!store.canUseFsrs}
      onReveal={reveal}
      onRate={(rating: FsrsRating) => void submitRating(rating)}
    />
  {/if}
</div>

<style>
  @media (min-width: 640px) {
    .fsrs-review-card {
      padding: 1.5rem;
    }

    .fsrs-review-front {
      font-size: 1.125rem;
      line-height: 1.75rem;
    }

    .fsrs-review-back {
      font-size: 1rem;
      line-height: 1.5rem;
    }
  }
</style>
