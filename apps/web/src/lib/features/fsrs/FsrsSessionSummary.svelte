<!--
  What a session of flashcards came to: how many answers, how many were recalled, how
  long one took, how they were rated, and another round of the cards that were missed.
-->
<script lang="ts">
  import CheckCircle2Icon from '@lucide/svelte/icons/check-circle-2';
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { clockTime, SESSION_RATINGS, type SessionStats } from '$lib/logic/fsrs-session.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { ratingLabel } from './fsrs-labels.ts';

  interface Props {
    stats: SessionStats;
    /** How many cards were rated `again`. */
    missed: number;
    canReview: boolean;
    locale: string;
    onReviewMissed: () => void;
    onClose: () => void;
  }

  let { stats, missed, canReview, locale, onReviewMissed, onClose }: Props = $props();

  const percent = $derived(new Intl.NumberFormat(locale, { style: 'percent' }));
  const seconds = $derived(new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }));
  const figures = $derived([
    { id: 'total', name: m.fsrs_session_reviewed(), value: String(stats.total) },
    { id: 'pass-rate', name: m.fsrs_session_pass_rate(), value: percent.format(stats.passRate) },
    {
      id: 'average',
      name: m.fsrs_session_average(),
      value: m.fsrs_session_seconds({ seconds: seconds.format(stats.averageMs / 1000) }),
    },
    { id: 'time', name: m.fsrs_session_time(), value: clockTime(stats.totalMs) },
  ]);

  /** The rating's button, which had the focus, is gone: a keyboard goes on from the heading. */
  function takeFocus(heading: HTMLElement): void {
    heading.focus({ preventScroll: true });
  }
</script>

<div
  class="fsrs-review-done flex flex-col items-center gap-3 rounded-xl border bg-background text-center"
  data-testid="fsrs-review-complete"
>
  <CheckCircle2Icon class="size-9 text-primary" aria-hidden="true" />
  <h3
    {@attach takeFocus}
    tabindex="-1"
    class="text-base font-semibold text-foreground outline-none"
  >
    {m.fsrs_review_done_title()}
  </h3>

  {#if stats.total > 0}
    <dl class="figures" data-testid="fsrs-session-figures">
      {#each figures as figure (figure.id)}
        <div class="figure rounded-lg border">
          <dt class="text-xs text-muted-foreground">{figure.name}</dt>
          <dd
            class="text-lg font-semibold text-foreground tabular-nums"
            data-testid="fsrs-session-{figure.id}"
          >
            {figure.value}
          </dd>
        </div>
      {/each}
    </dl>

    <div class="ratings" data-testid="fsrs-session-ratings">
      <div class="bar" aria-hidden="true">
        {#each SESSION_RATINGS as rating (rating)}
          {#if stats.counts[rating] > 0}
            <span class="segment" data-rating={rating} style:--share={stats.counts[rating]}></span>
          {/if}
        {/each}
      </div>
      <ul
        class="legend text-xs text-muted-foreground tabular-nums"
        aria-label={m.fsrs_session_ratings()}
      >
        {#each SESSION_RATINGS as rating (rating)}
          <li data-testid="fsrs-session-count-{rating}">
            <span class="swatch" data-rating={rating} aria-hidden="true"></span>
            {ratingLabel(rating)}
            <span class="font-medium text-foreground">{stats.counts[rating]}</span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  <div class="flex flex-wrap items-center justify-center gap-2">
    {#if missed > 0}
      <Button
        type="button"
        size="sm"
        disabled={!canReview}
        class="gap-1.5 roomy:min-h-touch"
        data-testid="fsrs-review-missed"
        onclick={onReviewMissed}
      >
        <RotateCcwIcon class="size-3.5" aria-hidden="true" />
        {m.fsrs_session_review_missed({ count: missed })}
      </Button>
    {/if}
    <Button type="button" variant="outline" size="sm" class="roomy:min-h-touch" onclick={onClose}>
      {m.fsrs_review_back_to_deck()}
    </Button>
  </div>
</div>

<style>
  .fsrs-review-done {
    padding: 1.5rem 1rem;
  }

  .figures {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0.5rem;
    width: 100%;
    max-width: 36rem;
  }

  .figure {
    display: flex;
    flex-direction: column;
    gap: 0.125rem;
    padding: 0.625rem 0.5rem;
  }

  .ratings {
    display: grid;
    gap: 0.5rem;
    width: 100%;
    max-width: 36rem;
  }

  .bar {
    display: flex;
    gap: 2px;
    height: 0.75rem;
  }

  .segment {
    flex: var(--share) 1 0;
    min-width: 0.25rem;
    border-radius: 2px;
  }

  .segment:first-child {
    border-start-start-radius: 4px;
    border-end-start-radius: 4px;
  }

  .segment:last-child {
    border-start-end-radius: 4px;
    border-end-end-radius: 4px;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.25rem 0.875rem;
  }

  .legend li {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
  }

  .swatch {
    width: 0.625rem;
    height: 0.625rem;
    border-radius: 2px;
  }

  /* The tones of the ratings' buttons (FsrsRatingBar.svelte), edged so that they part from the page. */
  [data-rating] {
    box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--foreground) 30%, transparent);
  }

  [data-rating='again'] {
    background: var(--destructive);
  }

  [data-rating='hard'] {
    background: var(--option-orange);
  }

  [data-rating='good'] {
    background: var(--option-green);
  }

  [data-rating='easy'] {
    background: var(--option-blue);
  }

  @media (min-width: 640px) {
    .fsrs-review-done {
      padding: 2rem;
    }

    .figures {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }
  }

  @media (forced-colors: active) {
    [data-rating] {
      forced-color-adjust: none;
    }
  }
</style>
