<!--
  Thumb-accessible (390px iPhone) and keyboard-first (`Space`, `1`–`4`) review
  control bar showing backend-computed FSRS next-interval previews on every
  rating button (`10m` / `2d` / `6d` / `14d`, localized for `ko`/`en`).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { formatFsrsInterval } from '$lib/logic/fsrs-format.ts';
  import type { FsrsIntervalPreviews, FsrsRating } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    revealed: boolean;
    intervals: FsrsIntervalPreviews;
    locale: string;
    busy: boolean;
    disabled: boolean;
    onReveal: () => void;
    onRate: (rating: FsrsRating) => void;
  }

  let { revealed, intervals, locale, busy, disabled, onReveal, onRate }: Props = $props();

  const ratings = $derived<
    readonly {
      rating: FsrsRating;
      key: string;
      label: string;
      preview: string;
      tone: string;
    }[]
  >([
    {
      rating: 'again',
      key: '1',
      label: m.fsrs_rate_again(),
      preview: formatFsrsInterval(intervals.again.intervalSeconds, locale),
      tone: 'border-destructive/40 bg-destructive/10 text-destructive hover:bg-destructive/20',
    },
    {
      rating: 'hard',
      key: '2',
      label: m.fsrs_rate_hard(),
      preview: formatFsrsInterval(intervals.hard.intervalSeconds, locale),
      tone: 'border-border bg-option-orange text-foreground',
    },
    {
      rating: 'good',
      key: '3',
      label: m.fsrs_rate_good(),
      preview: formatFsrsInterval(intervals.good.intervalSeconds, locale),
      tone: 'border-border bg-option-green text-foreground',
    },
    {
      rating: 'easy',
      key: '4',
      label: m.fsrs_rate_easy(),
      preview: formatFsrsInterval(intervals.easy.intervalSeconds, locale),
      tone: 'border-border bg-option-blue text-foreground',
    },
  ]);
</script>

<div
  class="fsrs-rating-bar sticky bottom-0 z-10 -mx-1 rounded-xl border bg-background/95 p-2.5 shadow-sm supports-backdrop-filter:backdrop-blur-xs"
  data-testid="fsrs-rating-bar"
>
  {#if !revealed}
    <Button
      type="button"
      class="min-h-touch w-full gap-2 text-base font-medium md:text-sm"
      data-testid="fsrs-reveal-button"
      onclick={onReveal}
    >
      <span>{m.fsrs_reveal_answer()}</span>
      <kbd
        class="fsrs-reveal-kbd hidden rounded border px-1.5 py-0.5 text-xs font-normal sm:inline"
      >
        {m.fsrs_shortcut_space()}
      </kbd>
    </Button>
  {:else}
    <div class="fsrs-rating-grid grid gap-2" role="group" aria-label={m.fsrs_deck_title()}>
      {#each ratings as item (item.rating)}
        <button
          type="button"
          disabled={busy || disabled}
          data-testid="fsrs-rate-{item.rating}"
          class={[
            'flex min-h-touch flex-col items-center justify-center gap-0.5 rounded-lg border px-1.5 py-2 text-center transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-50',
            item.rating !== 'again' && 'fsrs-rate-tone',
            item.tone,
          ]}
          onclick={() => {
            onRate(item.rating);
          }}
        >
          <span class="fsrs-rate-label flex items-center gap-1 text-xs font-semibold">
            <kbd
              class="fsrs-rate-kbd hidden rounded border px-1 leading-tight font-medium opacity-80 sm:inline"
            >
              {item.key}
            </kbd>
            {item.label}
          </span>
          <span
            class="fsrs-rate-interval text-xs font-medium tabular-nums"
            data-testid="fsrs-interval-{item.rating}"
          >
            {item.preview}
          </span>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .fsrs-rating-bar {
    padding-bottom: calc(0.625rem + var(--safe-bottom));
  }

  .fsrs-reveal-kbd {
    border-color: color-mix(in srgb, var(--primary-foreground) 30%, transparent);
    background-color: color-mix(in srgb, var(--primary-foreground) 15%, transparent);
  }

  .fsrs-rating-grid {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }

  .fsrs-rate-tone:hover {
    opacity: 0.9;
  }

  .fsrs-rate-kbd {
    border-color: color-mix(in srgb, currentColor 25%, transparent);
    font-size: 0.625rem;
  }

  .fsrs-rate-interval {
    opacity: 0.9;
  }

  @media (min-width: 640px) {
    .fsrs-rate-label {
      font-size: 0.875rem;
      line-height: 1.25rem;
    }
  }
</style>
