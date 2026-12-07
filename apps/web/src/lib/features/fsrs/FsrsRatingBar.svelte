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
      tone: 'border-border bg-option-orange text-foreground hover:opacity-90',
    },
    {
      rating: 'good',
      key: '3',
      label: m.fsrs_rate_good(),
      preview: formatFsrsInterval(intervals.good.intervalSeconds, locale),
      tone: 'border-border bg-option-green text-foreground hover:opacity-90',
    },
    {
      rating: 'easy',
      key: '4',
      label: m.fsrs_rate_easy(),
      preview: formatFsrsInterval(intervals.easy.intervalSeconds, locale),
      tone: 'border-border bg-option-blue text-foreground hover:opacity-90',
    },
  ]);
</script>

<div
  class="sticky bottom-0 z-10 -mx-1 rounded-xl border bg-background/95 p-2.5 pb-[calc(0.625rem+var(--safe-bottom))] shadow-sm backdrop-blur-sm"
  data-testid="fsrs-rating-bar"
>
  {#if !revealed}
    <Button
      type="button"
      class="min-h-touch w-full gap-2 text-base font-medium sm:text-sm"
      data-testid="fsrs-reveal-button"
      onclick={onReveal}
    >
      <span>{m.fsrs_reveal_answer()}</span>
      <kbd
        class="hidden rounded border border-primary-foreground/30 bg-primary-foreground/15 px-1.5 py-0.5 text-xs font-normal sm:inline"
      >
        {m.fsrs_shortcut_space()}
      </kbd>
    </Button>
  {:else}
    <div class="grid grid-cols-4 gap-2" role="group" aria-label={m.fsrs_deck_title()}>
      {#each ratings as item (item.rating)}
        <button
          type="button"
          disabled={busy || disabled}
          data-testid="fsrs-rate-{item.rating}"
          class={[
            'flex min-h-touch flex-col items-center justify-center gap-0.5 rounded-lg border px-1.5 py-2 text-center transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-50',
            item.tone,
          ]}
          onclick={() => {
            onRate(item.rating);
          }}
        >
          <span class="flex items-center gap-1 text-xs font-semibold sm:text-sm">
            <kbd
              class="hidden rounded border border-current/25 px-1 text-[10px] leading-tight font-medium opacity-80 sm:inline"
            >
              {item.key}
            </kbd>
            {item.label}
          </span>
          <span
            class="text-xs font-medium tabular-nums opacity-90"
            data-testid="fsrs-interval-{item.rating}"
          >
            {item.preview}
          </span>
        </button>
      {/each}
    </div>
  {/if}
</div>
