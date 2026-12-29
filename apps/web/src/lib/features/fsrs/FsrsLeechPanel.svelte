<!--
  The cards that keep being forgotten, folded until they are asked for: how each stands, the
  way back to its source, its rewording, and a review of these cards alone.
-->
<script lang="ts">
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
  import ExternalLinkIcon from '@lucide/svelte/icons/external-link';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import PlayIcon from '@lucide/svelte/icons/play';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { FsrsCardView } from '$lib/state/fsrs-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { sourceLabel } from './fsrs-labels.ts';
  import FsrsClozeText from './FsrsClozeText.svelte';

  interface Props {
    open: boolean;
    /** The leeches of the cards read, the most forgotten first. */
    leeches: readonly FsrsCardView[];
    /** How many cards were read, and how many there are to read (those due, or all). */
    loaded: number;
    total: number;
    /** Only the due cards were read. */
    dueOnly: boolean;
    /** Whether the cards are those asked for last, and not still those of the filter before. */
    ready: boolean;
    /** Whether the plan lets cards be changed and reviewed. */
    canEdit: boolean;
    busyIds: ReadonlySet<string>;
    /** The card whose source could not be opened from here. */
    unavailableId: string | undefined;
    locale: string;
    onJump: (card: FsrsCardView) => void;
    onEdit: (card: FsrsCardView) => void;
    onDrill: () => void;
  }

  let {
    open = $bindable(),
    leeches,
    loaded,
    total,
    dueOnly,
    ready,
    canEdit,
    busyIds,
    unavailableId,
    locale,
    onJump,
    onEdit,
    onDrill,
  }: Props = $props();

  const STEP = 20;
  const uid = $props.id();
  let most = $state(STEP);
  const left = $derived(leeches.length - most);
  const number = $derived(new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }));

  const standing = (card: FsrsCardView): string =>
    [
      m.fsrs_lapses({ count: card.lapses }),
      m.fsrs_leech_difficulty({ value: number.format(card.difficulty) }),
      m.fsrs_leech_stability({ days: number.format(card.stability) }),
    ].join(' · ');
</script>

<section
  class="rounded-xl border bg-background p-3.5"
  aria-label={m.fsrs_leech_title({ count: leeches.length })}
  data-testid="fsrs-leech-panel"
>
  <div class="flex flex-wrap items-center justify-between gap-2">
    <Button
      type="button"
      variant="ghost"
      size="sm"
      class="gap-1.5 roomy:min-h-touch"
      aria-expanded={open}
      aria-controls="{uid}-body"
      data-testid="fsrs-leech-toggle"
      onclick={() => {
        open = !open;
      }}
    >
      <ChevronRightIcon
        class={['size-3.5 transition-transform', open && 'rotate-90']}
        aria-hidden="true"
      />
      {m.fsrs_leech_title({ count: leeches.length })}
    </Button>
    <Button
      type="button"
      variant="outline"
      size="sm"
      disabled={!canEdit || !ready}
      class="gap-1.5 roomy:min-h-touch"
      data-testid="fsrs-leech-drill"
      onclick={onDrill}
    >
      <PlayIcon class="size-3.5" aria-hidden="true" />
      {m.fsrs_leech_drill({ count: leeches.length })}
    </Button>
  </div>

  {#if open}
    <div id="{uid}-body" class="body" data-testid="fsrs-leech-body">
      <p class="text-xs text-muted-foreground">{m.fsrs_leech_hint()}</p>
      {#if dueOnly}
        <p class="text-xs text-muted-foreground" data-testid="fsrs-leech-due-only">
          {m.fsrs_leech_due_only()}
        </p>
      {/if}
      {#if ready && loaded < total}
        <p class="text-xs text-muted-foreground" data-testid="fsrs-leech-cut">
          {m.fsrs_leech_cut({ loaded, total })}
        </p>
      {/if}
      <ul class="flex flex-col gap-2">
        {#each leeches.slice(0, most) as card (card.id)}
          <li
            class="flex flex-col gap-2 rounded-lg border p-3"
            data-testid="fsrs-leech-item"
            data-card-id={card.id}
          >
            <div class="front text-sm text-foreground">
              <FsrsClozeText
                cardKind={card.cardKind}
                front={card.front}
                clozeIndex={card.clozeIndex}
                revealed
                testId="fsrs-leech-front"
              />
            </div>
            <div class="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
              <span class="tabular-nums" data-testid="fsrs-leech-standing">{standing(card)}</span>
              {#each new Set(card.tags) as tag (tag)}
                <span class="rounded-full bg-muted px-2 py-0.5 break-words">#{tag}</span>
              {/each}
            </div>
            <div class="flex flex-wrap items-center gap-2">
              {#if card.source}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  title={m.fsrs_source_jump()}
                  class="source gap-1.5 roomy:min-h-touch"
                  data-testid="fsrs-leech-jump"
                  onclick={() => {
                    onJump(card);
                  }}
                >
                  <ExternalLinkIcon class="size-3.5" aria-hidden="true" />
                  <span class="truncate">{sourceLabel(card.source)}</span>
                </Button>
              {/if}
              {#if canEdit}
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={busyIds.has(card.id)}
                  class="gap-1.5 roomy:min-h-touch"
                  data-testid="fsrs-leech-edit"
                  onclick={() => {
                    onEdit(card);
                  }}
                >
                  <PencilIcon class="size-3.5" aria-hidden="true" />
                  {m.fsrs_edit_card()}
                </Button>
              {/if}
            </div>
            {#if unavailableId === card.id}
              <p class="text-xs text-destructive" role="alert" data-testid="fsrs-leech-unavailable">
                {m.fsrs_source_unavailable()}
              </p>
            {/if}
          </li>
        {/each}
      </ul>
      {#if left > 0}
        <Button
          type="button"
          variant="outline"
          size="sm"
          class="self-center roomy:min-h-touch"
          data-testid="fsrs-leech-more"
          onclick={() => {
            most += STEP;
          }}
        >
          {m.fsrs_show_more({ count: Math.min(left, STEP) })}
        </Button>
      {/if}
    </div>
  {/if}
</section>

<style>
  .body {
    display: flex;
    flex-direction: column;
    gap: 0.625rem;
    padding-top: 0.75rem;
  }

  /* A preview: the rest of a long card is in its editor and in the review. */
  .front {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    line-clamp: 3;
    -webkit-line-clamp: 3;
  }

  section :global(.source) {
    max-width: 100%;
  }
</style>
